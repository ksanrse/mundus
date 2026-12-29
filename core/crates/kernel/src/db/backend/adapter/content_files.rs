use super::*;
use crate::db::{ContentFileChunkQuery, ContentFileStoreQuery, MissingContentFilesQuery};
use ::domain::sync_storage::{
    ContentFileChunk, IncomingContentFile, SyncContentFilePort, CONTENT_FILE_CHUNK_BYTES,
};
use ::store::content_files::{ContentHash, PendingFile};

#[async_trait::async_trait]
impl SyncContentFilePort for SqliteStorageBackend {
    async fn missing_content_files(&self) -> Result<Vec<String>, String> {
        let missing = self
            .db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                MissingContentFilesQuery,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(missing.iter().map(ToString::to_string).collect())
    }

    async fn content_file_chunk(
        &self,
        peer_device_id: &str,
        sha256: &str,
        offset: u64,
    ) -> Result<Option<ContentFileChunk>, String> {
        let Some(hash) = ContentHash::parse(sha256) else {
            return Ok(None);
        };
        let chunk = self
            .db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                ContentFileChunkQuery {
                    peer_device_id: peer_device_id.to_owned(),
                    hash,
                    offset,
                    limit: CONTENT_FILE_CHUNK_BYTES,
                },
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(chunk.map(|(total_size, bytes)| ContentFileChunk { total_size, bytes }))
    }

    async fn receive_content_file(
        &self,
        sha256: &str,
    ) -> Result<Box<dyn IncomingContentFile>, String> {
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
        let file = files.begin().map_err(|error| error.to_string())?;
        Ok(Box::new(Incoming { hash, file }))
    }
}

struct Incoming {
    hash: ContentHash,
    file: PendingFile,
}

impl IncomingContentFile for Incoming {
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.file.write(bytes).map_err(|error| error.to_string())
    }

    fn commit(self: Box<Self>) -> Result<(), String> {
        let stored = self
            .file
            .commit_expecting(&self.hash)
            .map_err(|error| error.to_string())?;
        crate::events::emit_event(serde_json::json!({
            "event": "content_file_available",
            "sha256": stored.hash.as_str(),
        }));
        Ok(())
    }
}
