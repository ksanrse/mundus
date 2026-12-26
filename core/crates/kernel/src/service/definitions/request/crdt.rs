use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CrdtResolveParams {
    pub(crate) object_id: String,
    #[serde(default)]
    pub(crate) type_id: Option<String>,
    pub(crate) conflict_digest: String,
    pub(crate) resolution_id: String,
    pub(crate) intent_id: String,
    pub(crate) seen_variant_digests: Vec<String>,
    pub(crate) choice: String,
    #[serde(default)]
    pub(crate) expected_conflict_digest: Option<String>,
    #[serde(default, rename = "device_id")]
    pub(crate) device_id: Option<String>,
}
