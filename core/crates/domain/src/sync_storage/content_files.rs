//! Content files a sync session moves between devices. A backend without a
//! file store keeps the defaults: it asks for nothing and serves nothing.

use std::time::{Duration, Instant};

/// Payload of one file frame, small enough not to hold back other changes.
pub const CONTENT_FILE_CHUNK_BYTES: usize = 256 * 1024;

/// How long one look at a peer's right to a file stands while its policy does
/// not change. The look reads every object.
pub const CONTENT_FILE_GRANT_TTL: Duration = Duration::from_secs(5);

/// A peer was found allowed to receive a file; kept for one transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentFileGrant {
    pub peer_device_id: String,
    pub sha256: String,
    /// Revision and digest of the peer's active sync policy, if it has one.
    pub policy: Option<(i64, String)>,
    pub checked_at: Instant,
}

pub struct ContentFileChunk {
    pub total_size: u64,
    pub bytes: Vec<u8>,
    pub grant: ContentFileGrant,
}

/// Positions up to which object changes have been searched for references.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContentFileCursor {
    pub feed: i64,
    pub task_journal: i64,
}

pub struct ContentFileScan {
    /// Referenced files this device does not have.
    pub missing: Vec<String>,
    pub cursor: ContentFileCursor,
    /// Every object was read, not only the changed ones.
    pub full: bool,
}

pub enum ContentFileReceipt {
    Start(Box<dyn IncomingContentFile>),
    /// The file is already here.
    Present,
    /// Another peer is sending it now.
    Busy,
}

pub trait IncomingContentFile: Send + Sync {
    fn write(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Put the file in place only if the bytes match the address asked for.
    fn commit(self: Box<Self>) -> Result<(), String>;
}

#[async_trait::async_trait]
pub trait SyncContentFilePort: Send + Sync {
    /// Missing files named by objects changed since the cursor, or by any
    /// object without one.
    async fn missing_content_files(
        &self,
        since: Option<ContentFileCursor>,
    ) -> Result<ContentFileScan, String> {
        Ok(ContentFileScan {
            missing: Vec::new(),
            cursor: since.unwrap_or_default(),
            full: false,
        })
    }

    /// `None` when the file is not here or the peer may not have it.
    async fn content_file_chunk(
        &self,
        _peer_device_id: &str,
        _sha256: &str,
        _offset: u64,
        _grant: Option<ContentFileGrant>,
    ) -> Result<Option<ContentFileChunk>, String> {
        Ok(None)
    }

    async fn receive_content_file(&self, _sha256: &str) -> Result<ContentFileReceipt, String> {
        Err("content files are not stored here".into())
    }
}
