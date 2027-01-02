use serde::{Deserialize, Serialize};

/// One match returned by the object search use case.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub file: String,
    pub line: usize,
    pub text: String,
    pub entry_id: String,
}

/// Filter, pagination, and ordering parameters accepted by `objects.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectsListParams {
    #[serde(default)]
    pub type_id: Option<String>,
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub summaries: bool,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u64>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub activity: Option<String>,
    #[serde(default)]
    pub sort_by: Option<String>,
    #[serde(default)]
    pub include_deleted: Option<bool>,
}

impl ObjectsListParams {
    /// Returns true when any structured event-time or health filter is set.
    pub fn has_structured_filters(&self) -> bool {
        self.from.is_some()
            || self.to.is_some()
            || self.source.is_some()
            || self.device_id.is_some()
            || self.activity.is_some()
            || self.sort_by.is_some()
            || self.include_deleted.is_some()
    }
}
