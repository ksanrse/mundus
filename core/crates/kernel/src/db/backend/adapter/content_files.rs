use super::*;
use crate::db::{ContentFileChunkQuery, ContentFileStoreQuery, MissingContentFilesQuery};
use ::domain::sync_storage::{
    ContentFileChunk, ContentFileCursor, ContentFileGrant, ContentFileReceipt, ContentFileScan,
    IncomingContentFile, SyncContentFilePort, CONTENT_FILE_CHUNK_BYTES,
};
use ::store::content_files::{ContentFiles, ContentHash, PendingFile};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

#[async_trait::async_trait]
impl SyncContentFilePort for SqliteStorageBackend {
    async fn missing_content_files(
        &self,
        since: Option<ContentFileCursor>,
    ) -> Result<ContentFileScan, String> {
        self.db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                MissingContentFilesQuery { since },
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn content_file_chunk(
        &self,
        peer_device_id: &str,
        sha256: &str,
        offset: u64,
        grant: Option<ContentFileGrant>,
    ) -> Result<Option<ContentFileChunk>, String> {
        let Some(hash) = ContentHash::parse(sha256) else {
            return Ok(None);
        };
        self.db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                ContentFileChunkQuery {
                    peer_device_id: peer_device_id.to_owned(),
                    hash,
                    offset,
                    limit: CONTENT_FILE_CHUNK_BYTES,
                    grant,
                    now: self.now(),
                },
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn receive_content_file(&self, sha256: &str) -> Result<ContentFileReceipt, String> {
        let hash = ContentHash::parse(sha256).ok_or("invalid content file address")?;
        let files = self
            .db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                ContentFileStoreQuery,
            )
            .await
            .map_err(|error| error.to_string())?
            .ok_or("content files are not stored here")?;
        // The claim comes first: whoever held it has either stored the file or
        // given up by the time the next one looks.
        let Some(claim) = Claim::take(&self.incoming_files, &hash) else {
            return Ok(ContentFileReceipt::Busy);
        };
        if files.path(&hash).exists() {
            return Ok(ContentFileReceipt::Present);
        }
        let file = files.begin().map_err(|error| error.to_string())?;
        Ok(ContentFileReceipt::Start(Box::new(Incoming {
            files,
            hash,
            file,
            _claim: claim,
        })))
    }
}

/// One download of a file at a time, whichever peer it comes from.
struct Claim {
    claimed: Arc<Mutex<HashSet<String>>>,
    sha256: String,
}

impl Claim {
    fn take(claimed: &Arc<Mutex<HashSet<String>>>, hash: &ContentHash) -> Option<Self> {
        let sha256 = hash.to_string();
        let free = claimed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(sha256.clone());
        // Built only when free: dropping a claim releases it.
        free.then(|| Self {
            claimed: Arc::clone(claimed),
            sha256,
        })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.claimed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.sha256);
    }
}

struct Incoming {
    files: ContentFiles,
    hash: ContentHash,
    file: PendingFile,
    _claim: Claim,
}

impl IncomingContentFile for Incoming {
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.file.write(bytes).map_err(|error| error.to_string())
    }

    fn commit(self: Box<Self>) -> Result<(), String> {
        // A local upload may have stored it meanwhile: nothing new to announce.
        let present = self.files.path(&self.hash).exists();
        let stored = self
            .file
            .commit_expecting(&self.hash)
            .map_err(|error| error.to_string())?;
        if !present {
            crate::events::emit_event(serde_json::json!({
                "event": "content_file_available",
                "sha256": stored.hash.as_str(),
            }));
        }
        Ok(())
    }
}
