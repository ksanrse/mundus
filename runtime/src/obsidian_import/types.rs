//! Request and response shapes for `import.obsidian.*` operations.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredVault {
    pub path: String,
    pub name: String,
    pub exists: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsidianVaultConfig {
    pub daily_folder: Option<String>,
    pub daily_format: Option<String>,
    pub weekly_folder: Option<String>,
    pub weekly_format: Option<String>,
    pub monthly_folder: Option<String>,
    pub monthly_format: Option<String>,
    pub quarterly_folder: Option<String>,
    pub quarterly_format: Option<String>,
    pub yearly_folder: Option<String>,
    pub yearly_format: Option<String>,
    pub template_folders: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PeriodKind {
    Daily,
    Weekly,
    Monthly,
    Quarterly,
    Yearly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PeriodPlacement {
    Start,
    #[default]
    End,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodicRule {
    pub as_journal: bool,
    #[serde(default)]
    pub placement: PeriodPlacement,
}

impl Default for PeriodicRule {
    fn default() -> Self {
        Self {
            as_journal: false,
            placement: PeriodPlacement::End,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodicSelection {
    #[serde(default)]
    pub weekly: PeriodicRule,
    #[serde(default)]
    pub monthly: PeriodicRule,
    #[serde(default)]
    pub quarterly: PeriodicRule,
    #[serde(default)]
    pub yearly: PeriodicRule,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodicBucketSummary {
    pub kind: PeriodKind,
    pub count: usize,
    pub sample_title: String,
    pub sample_start_date: String,
    pub sample_end_date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderCandidate {
    pub path: String,
    pub name: String,
    pub file_count: usize,
    pub suggested_journal_count: usize,
    pub maybe_journal: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCandidate {
    pub rel_path: String,
    pub title: String,
    pub folder: String,
    pub suggested_journal: bool,
    pub maybe_journal: bool,
    pub reason: Option<String>,
    pub period: Option<PeriodKind>,
    pub resolved_date: String,
    pub date_source: String,
    pub size_bytes: u64,
    pub tags_count: usize,
    pub links_count: usize,
    pub embeds_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageInventory {
    pub total_count: usize,
    pub total_bytes: u64,
    pub over_limit_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedEntry {
    pub rel_path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedSummary {
    pub templates: usize,
    pub hidden: usize,
    pub scripts: usize,
    pub unsupported: Vec<SkippedEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStats {
    pub total_markdown: usize,
    pub suggested_journal_count: usize,
    pub maybe_journal_count: usize,
    pub regular_notes_count: usize,
    pub total_links: usize,
    pub unresolved_links: usize,
    pub total_tags: usize,
    pub scan_duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanPlan {
    pub vault_path: String,
    pub vault_name: String,
    pub config: ObsidianVaultConfig,
    pub folders: Vec<FolderCandidate>,
    pub files: Vec<FileCandidate>,
    pub periodic_summary: Vec<PeriodicBucketSummary>,
    pub images: ImageInventory,
    pub skipped: SkippedSummary,
    pub stats: ScanStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRequest {
    pub vault_path: String,
    #[serde(default)]
    pub journal_paths: Vec<String>,
    #[serde(default)]
    pub periodic: PeriodicSelection,
    #[serde(default)]
    pub sync_mode: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub vault_path: String,
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub notes_imported: usize,
    pub journal_imported: usize,
    pub tags_created: usize,
    pub links_created: usize,
    pub images_stored: usize,
    pub images_skipped_over_limit: usize,
    pub images_stored_bytes: u64,
    pub skipped_templates: usize,
    pub skipped_unsupported: usize,
    pub unresolved_links: Vec<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportJobStatus {
    pub job_id: String,
    pub status: String,
    pub phase: String,
    pub current: usize,
    pub total: usize,
    pub current_file: String,
    pub report: Option<ImportReport>,
    pub error: Option<String>,
}
