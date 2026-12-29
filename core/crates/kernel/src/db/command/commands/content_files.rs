use super::super::{sealed, CommandClass, CommandContext, DbError, StoreReadQuery};
use ::store::content_files::{ContentFiles, ContentHash};

pub(crate) struct ContentFileStoreQuery;
pub(crate) struct MissingContentFilesQuery;
pub(crate) struct ContentFileChunkQuery {
    pub(crate) peer_device_id: String,
    pub(crate) hash: ContentHash,
    pub(crate) offset: u64,
    pub(crate) limit: usize,
}

impl sealed::Sealed for ContentFileStoreQuery {}
impl sealed::Sealed for MissingContentFilesQuery {}
impl sealed::Sealed for ContentFileChunkQuery {}

impl StoreReadQuery for ContentFileStoreQuery {
    type Output = Option<ContentFiles>;

    fn class(&self) -> CommandClass {
        CommandClass::SyncLive
    }

    fn weight(&self) -> usize {
        1
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_system_sync()?;
        Ok(capabilities.content_files())
    }
}

impl StoreReadQuery for MissingContentFilesQuery {
    type Output = Vec<ContentHash>;

    fn class(&self) -> CommandClass {
        CommandClass::SyncLive
    }

    fn weight(&self) -> usize {
        1
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_system_sync()?;
        capabilities
            .missing_content_files()
            .map_err(DbError::Storage)
    }
}

impl StoreReadQuery for ContentFileChunkQuery {
    type Output = Option<(u64, Vec<u8>)>;

    fn class(&self) -> CommandClass {
        CommandClass::SyncLive
    }

    fn weight(&self) -> usize {
        self.limit
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_system_sync()?;
        capabilities
            .content_file_chunk(&self.peer_device_id, &self.hash, self.offset, self.limit)
            .map_err(DbError::Storage)
    }
}
