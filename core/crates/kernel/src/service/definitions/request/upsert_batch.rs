//! The envelope of `objects.upsert.batch`: field-for-field the params a
//! single `objects.upsert` request carries, so an existing single write
//! lifts into a batch without reshaping. Kept in its own file so
//! `request.rs` stays under the source-size limit.

use super::*;

/// One element of `objects.upsert.batch`. Wire keys match the single
/// `objects.upsert` params exactly: `object`, `expectedSnapshot`,
/// `operationId`, `device_id`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ObjectUpsertEnvelope {
    pub(crate) object: MundusCoreObjectWrite,
    #[serde(default, rename = "expectedSnapshot")]
    pub(crate) expected_snapshot: Option<ObjectWriteSnapshot>,
    #[serde(default, rename = "operationId")]
    pub(crate) operation_id: Option<String>,
    #[serde(default)]
    pub(crate) device_id: Option<String>,
}
