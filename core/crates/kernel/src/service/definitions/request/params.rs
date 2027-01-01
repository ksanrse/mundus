use super::*;

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DataVolumeScope {
    pub(crate) type_id: String,
    pub(crate) type_version: String,
    pub(crate) fields: Vec<String>,
}

impl TryFrom<DataVolumeScope> for ::store::data_volume::DataVolumeScope {
    type Error = String;

    fn try_from(scope: DataVolumeScope) -> Result<Self, Self::Error> {
        Self::new(scope.type_id, scope.type_version, scope.fields)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SyncPolicyRuleInput {
    pub(crate) resource_kind: String,
    pub(crate) resource_id: String,
    pub(crate) mode: ::domain::selective_sync::SyncMode,
    #[serde(default = "default_sync_filter")]
    pub(crate) filter: Value,
}

fn default_sync_filter() -> Value {
    json!({})
}

/// Parameter names an operation accepts. Operations listed here reject any
/// other key instead of silently ignoring it: there are no old clients left to
/// keep tolerant, and a misspelled field must not look like "no value".
fn accepted_parameter_names(operation: &str) -> Option<&'static [&'static str]> {
    match operation {
        "types.register" => Some(&["typeId", "version", "schema", "name", "appId"]),
        "usage.apps.labels" => Some(&["app_ids"]),
        "usage.timeline" => Some(&["day", "device_id", "offset", "limit", "include_titles"]),
        "sync.node.status" => Some(&["node", "op"]),
        "sync.node.op" => Some(&["node", "op", "params"]),
        _ => None,
    }
}

/// Rejects parameter keys the operation does not document.
pub(crate) fn reject_unknown_parameters(
    operation: &str,
    params: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    let Some(accepted) = accepted_parameter_names(operation) else {
        return Ok(());
    };
    for key in params.keys() {
        if !accepted.contains(&key.as_str()) {
            return Err(format!(
                "{operation} does not accept parameter '{key}'; expected one of {}",
                accepted.join(", ")
            ));
        }
    }
    Ok(())
}
