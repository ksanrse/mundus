use serde::{Deserialize, Serialize};

/// Pull transfer of one content file: the receiver asks for one chunk at a
/// time, so a file never queues ahead of ordinary changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContentFileFrame {
    Request {
        sha256: String,
        offset: u64,
    },
    Chunk {
        sha256: String,
        offset: u64,
        total_size: u64,
        /// Base64.
        data: String,
    },
    /// Not held here, or not for this peer.
    Unavailable {
        sha256: String,
    },
}
