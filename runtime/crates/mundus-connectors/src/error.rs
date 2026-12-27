//! The error type every connector-runtime failure maps into.

use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConnectorError {
    #[error("connector manifest unreadable at {path}: {source}")]
    ManifestIo {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("invalid connector manifest: {0}")]
    InvalidManifest(String),

    #[error("connector entry unreadable at {path}: {source}")]
    EntryIo {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error(
        "connector {id} entry integrity mismatch: manifest pins sha256 {expected}, actual {actual}"
    )]
    IntegrityMismatch {
        id: String,
        expected: String,
        actual: String,
    },

    #[error("connector {id} {installed} is already installed; candidate {candidate} is not newer")]
    NotNewer {
        id: String,
        installed: String,
        candidate: String,
    },

    #[error("connector bundle catalog unreadable at {path}: {source}")]
    CatalogIo {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("invalid connector bundle catalog: {0}")]
    InvalidCatalog(String),

    #[error("connector {id} bundle integrity mismatch: {detail}")]
    BundleIntegrity { id: String, detail: String },

    #[error("connector vm failure: {0}")]
    Vm(String),

    #[error("connector js failed: {0}")]
    Js(String),
}
