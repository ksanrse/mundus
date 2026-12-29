//! Content files a sync session moves between devices. A backend without a
//! file store keeps the defaults: it asks for nothing and serves nothing.

/// Payload of one file frame, small enough not to hold back other changes.
pub const CONTENT_FILE_CHUNK_BYTES: usize = 256 * 1024;

pub struct ContentFileChunk {
    pub total_size: u64,
    pub bytes: Vec<u8>,
}

pub trait IncomingContentFile: Send + Sync {
    fn write(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Put the file in place only if the bytes match the address asked for.
    fn commit(self: Box<Self>) -> Result<(), String>;
}

#[async_trait::async_trait]
pub trait SyncContentFilePort: Send + Sync {
    /// Addresses that local objects refer to and this device does not have.
    async fn missing_content_files(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// `None` when the file is not here or the peer may not have it.
    async fn content_file_chunk(
        &self,
        _peer_device_id: &str,
        _sha256: &str,
        _offset: u64,
    ) -> Result<Option<ContentFileChunk>, String> {
        Ok(None)
    }

    async fn receive_content_file(
        &self,
        _sha256: &str,
    ) -> Result<Box<dyn IncomingContentFile>, String> {
        Err("content files are not stored here".into())
    }
}
