use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

use super::ReadCapabilities;
use crate::content_files::{peer_may_receive, referenced_files, ContentFiles, ContentHash};

impl ReadCapabilities<'_> {
    /// The file store of this database; an in-memory database has none.
    pub fn content_files(&self) -> Option<ContentFiles> {
        self.connection
            .path()
            .filter(|path| !path.is_empty())
            .map(ContentFiles::beside_database)
    }

    /// Referenced files that are not here yet.
    pub fn missing_content_files(&self) -> Result<Vec<ContentHash>, String> {
        let Some(files) = self.content_files() else {
            return Ok(Vec::new());
        };
        Ok(referenced_files(self.connection)?
            .into_iter()
            .filter(|hash| !files.path(hash).exists())
            .collect())
    }

    /// Up to `limit` bytes at `offset` and the file's size, if the file is here
    /// and the peer may have it.
    pub fn content_file_chunk(
        &self,
        peer_device_id: &str,
        hash: &ContentHash,
        offset: u64,
        limit: usize,
    ) -> Result<Option<(u64, Vec<u8>)>, String> {
        let Some(files) = self.content_files() else {
            return Ok(None);
        };
        if !peer_may_receive(self.connection, peer_device_id, hash)? {
            return Ok(None);
        }
        let mut file = match File::open(files.path(hash)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let read = |file: &mut File| -> io::Result<(u64, Vec<u8>)> {
            let size = file.metadata()?.len();
            file.seek(SeekFrom::Start(offset))?;
            let mut bytes = Vec::new();
            file.take(limit as u64).read_to_end(&mut bytes)?;
            Ok((size, bytes))
        };
        let (size, bytes) = read(&mut file).map_err(|error| error.to_string())?;
        Ok((!bytes.is_empty()).then_some((size, bytes)))
    }
}
