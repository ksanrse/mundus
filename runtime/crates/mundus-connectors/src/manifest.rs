//! The connector manifest (`connector.json`) and its validation.

use serde::{Deserialize, Serialize};

use crate::error::ConnectorError;

/// The manifest file name every connector package carries.
pub const MANIFEST_FILE_NAME: &str = "connector.json";

/// A connector package manifest.
///
/// `entry_sha256` pins the entry file's sha256 (lowercase hex); the
/// installer refuses a package whose entry does not match, and the loader
/// re-verifies before every run.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ConnectorManifest {
    /// Stable connector id; also the directory name under the connectors
    /// data dir, so it must be a single safe path component.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Semver version; updates must be strictly newer.
    pub version: String,
    /// Entry JS file name inside the package directory.
    pub entry: String,
    /// Lowercase hex sha256 of the entry file.
    #[serde(rename = "entrySha256")]
    pub entry_sha256: String,
    /// SDK operations this connector declares it needs; every SDK call is
    /// checked against this list.
    #[serde(default)]
    pub permissions: Vec<String>,
}

impl ConnectorManifest {
    /// Parse and validate a manifest from its JSON text.
    pub fn parse(json: &str) -> Result<Self, ConnectorError> {
        let manifest: Self = serde_json::from_str(json)
            .map_err(|error| ConnectorError::InvalidManifest(format!("does not parse: {error}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// The manifest's semver version.
    pub fn version(&self) -> Result<semver::Version, ConnectorError> {
        semver::Version::parse(&self.version).map_err(|error| {
            ConnectorError::InvalidManifest(format!(
                "version {:?} is not semver: {error}",
                self.version
            ))
        })
    }

    /// Whether the manifest declares `operation` in `permissions`.
    pub fn permits(&self, operation: &str) -> bool {
        self.permissions
            .iter()
            .any(|permission| permission == operation)
    }

    /// Validate every field that later stages rely on for safety.
    pub fn validate(&self) -> Result<(), ConnectorError> {
        let invalid = |field: &str, why: &str| {
            ConnectorError::InvalidManifest(format!("field {field:?} {why}"))
        };
        if !valid_id(&self.id) {
            return Err(invalid(
                "id",
                "must be non-empty lowercase [a-z0-9._-] and a single path component",
            ));
        }
        if self.name.is_empty() {
            return Err(invalid("name", "must be non-empty"));
        }
        self.version()?;
        if !valid_file_name(&self.entry) {
            return Err(invalid(
                "entry",
                "must be a single file name, no path separators",
            ));
        }
        if !valid_sha256_hex(&self.entry_sha256) {
            return Err(invalid(
                "entrySha256",
                "must be 64 lowercase hex characters",
            ));
        }
        for permission in &self.permissions {
            if permission.is_empty() {
                return Err(invalid("permissions", "must not contain empty strings"));
            }
        }
        Ok(())
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

fn valid_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\\')
}

fn valid_sha256_hex(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
