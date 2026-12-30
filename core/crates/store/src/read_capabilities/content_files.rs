use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

use super::ReadCapabilities;
use crate::content_files::{peer_grant, referenced_files, ContentFiles, ContentHash};
use domain::sync_storage::{
    ContentFileChunk, ContentFileCursor, ContentFileGrant, ContentFileScan,
};

impl ReadCapabilities<'_> {
    /// The file store of this database; an in-memory database has none.
    pub fn content_files(&self) -> Option<ContentFiles> {
        self.connection
            .path()
            .filter(|path| !path.is_empty())
            .and_then(|path| ContentFiles::beside_database(path).ok())
    }

    /// Referenced files that are not here; see `referenced_files`.
    pub fn missing_content_files(
        &self,
        since: Option<ContentFileCursor>,
    ) -> Result<ContentFileScan, String> {
        let Some(files) = self.content_files() else {
            return Ok(ContentFileScan {
                missing: Vec::new(),
                cursor: since.unwrap_or_default(),
                full: false,
            });
        };
        let (referenced, cursor, full) = referenced_files(self.connection, since)?;
        let missing = referenced
            .into_iter()
            .filter(|hash| !files.path(hash).exists())
            .map(|hash| hash.to_string())
            .collect();
        Ok(ContentFileScan {
            missing,
            cursor,
            full,
        })
    }

    /// Up to `limit` bytes at `offset`, if the file is here and the peer may
    /// have it.
    pub fn content_file_chunk(
        &self,
        peer_device_id: &str,
        hash: &ContentHash,
        offset: u64,
        limit: usize,
        grant: Option<ContentFileGrant>,
        now: std::time::Instant,
    ) -> Result<Option<ContentFileChunk>, String> {
        let Some(files) = self.content_files() else {
            return Ok(None);
        };
        // Looking for the file first keeps a request for an absent one cheap.
        let mut file = match File::open(files.path(hash)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let Some(grant) = peer_grant(self.connection, peer_device_id, hash, grant, now)? else {
            return Ok(None);
        };
        let read = |file: &mut File| -> io::Result<(u64, Vec<u8>)> {
            let size = file.metadata()?.len();
            file.seek(SeekFrom::Start(offset))?;
            let mut bytes = Vec::new();
            file.take(limit as u64).read_to_end(&mut bytes)?;
            Ok((size, bytes))
        };
        let (total_size, bytes) = read(&mut file).map_err(|error| error.to_string())?;
        Ok((!bytes.is_empty()).then_some(ContentFileChunk {
            total_size,
            bytes,
            grant,
        }))
    }
}
