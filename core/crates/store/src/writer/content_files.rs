use std::time::SystemTime;

use super::{SqliteWriter, StoreTransactionFailure};
use crate::content_files::{collect_unneeded, CleanupReport, ContentFiles, ContentHash};

impl SqliteWriter {
    /// One cleanup pass in a write transaction, so that no object can start
    /// referring to a file between the check and the removal.
    pub fn collect_content_files(
        &mut self,
        files: &ContentFiles,
        now: SystemTime,
        before_remove: &mut dyn FnMut(&ContentHash),
    ) -> Result<CleanupReport, StoreTransactionFailure<String>> {
        self.write_with_capabilities(|capabilities| {
            collect_unneeded(capabilities.transaction, files, now, before_remove)
        })
    }
}
