use super::*;

#[path = "request/params.rs"]
mod params;
pub(crate) use params::*;

#[cfg(test)]
impl Request {
    /// `objects.list` with no filters — the plain listing the old
    /// `list_objects` operation was.
    pub(crate) fn objects_list_all() -> Self {
        Self::ObjectsList(::domain::object_read::ObjectsListParams::default())
    }
}

/// Every operation name on the wire lives in `names.rs` (kept out of this
/// file to stay under the source-size limit); `Request` owns the routing —
/// each variant is its handler — so the table is checked against the router
/// rather than used by it: `operation_names_are_lowercase_dotted_and_complete`
/// fails when the two drift apart.
#[path = "request/crdt.rs"]
mod crdt;
pub(crate) use crdt::CrdtResolveParams;
#[cfg(test)]
#[path = "request/names.rs"]
mod names;
#[cfg(test)]
pub(crate) use names::{OPERATION_ALIASES, OPERATION_NAMES};

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub(crate) enum Request {
    #[serde(rename = "usage.apps.upsert")]
    UpsertTrackedApp {
        tracked_app: TrackedApp,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "usage.apps.delete")]
    DeleteTrackedApp {
        id: String,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "usage.sessions.upsert")]
    UpsertUsageSession {
        usage_session: UsageSession,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "usage.sessions.delete")]
    DeleteUsageSession {
        id: String,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "usage.events.upsert")]
    UpsertUsageEvent {
        usage_event: UsageEvent,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "usage.events.delete")]
    DeleteUsageEvent {
        id: String,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "usage.spans.upsert")]
    UpsertUsageSpan { usage_span: UsageSpanWrite },
    /// Many spans, one transaction: an importer or a demo seed that writes a
    /// year of usage cannot pay a commit per span.
    #[serde(rename = "usage.spans.batch")]
    UpsertUsageSpansBatch { usage_spans: Vec<UsageSpanWrite> },
    #[serde(rename = "usage.totals")]
    GetUsageTitleTotal { query: String },
    /// Either the trailing `range_days` window or the exact `[from_ms, to_ms)`
    /// interval; the two forms are mutually exclusive per request.
    #[serde(rename = "usage.analytics", alias = "get_usage_analytics")]
    GetUsageAnalytics {
        #[serde(default)]
        range_days: Option<i64>,
        #[serde(default)]
        from_ms: Option<i64>,
        #[serde(default)]
        to_ms: Option<i64>,
        #[serde(default)]
        top_apps_limit: Option<i64>,
        #[serde(default)]
        recent_sessions_limit: Option<i64>,
    },
    #[serde(rename = "usage.processes.recent")]
    ListRecentUsageProcesses {
        #[serde(default)]
        limit: Option<i64>,
    },
    #[serde(rename = "usage.processes.search")]
    SearchUsageProcesses {
        query: String,
        #[serde(default)]
        limit: Option<i64>,
    },
    #[serde(rename = "usage.summary")]
    UsageSummary {
        bindings: Vec<UsageTimeBinding>,
        #[serde(default)]
        range_start: Option<String>,
        #[serde(default)]
        range_end: Option<String>,
    },
    #[serde(rename = "usage.apps.labels")]
    UsageAppLabels { app_ids: Vec<String> },
    /// Read-only chronological page of the compact spans stored for one UTC
    /// day. `offset`/`limit` page through the day as it is at read time.
    #[serde(rename = "usage.timeline")]
    UsageTimeline {
        day: String,
        #[serde(default)]
        device_id: Option<String>,
        #[serde(default)]
        offset: Option<i64>,
        #[serde(default)]
        limit: Option<i64>,
        #[serde(default)]
        include_titles: bool,
    },
    /// Every stored day of `[from_day, to_day]` in one call: a round trip per
    /// day is ten seconds of waiting for a page that shows a year.
    #[serde(rename = "usage.timeline.range")]
    UsageTimelineRange {
        from_day: String,
        to_day: String,
        #[serde(default)]
        device_id: Option<String>,
        #[serde(default)]
        include_titles: bool,
    },
    /// One read door for objects: supports ids, text search, pagination, and
    /// structured event-time/source/device/activity filtering.
    #[serde(rename = "objects.list")]
    ObjectsList(::domain::object_read::ObjectsListParams),
    #[serde(rename = "metrics.append")]
    MetricsAppend {
        samples: Vec<::domain::metrics::MetricSampleInput>,
    },
    #[serde(rename = "metrics.query")]
    MetricsQuery(::domain::metrics::MetricQueryParams),
    #[serde(rename = "metrics.series")]
    MetricsSeries {
        #[serde(default)]
        source: Option<String>,
        #[serde(default, rename = "deviceId")]
        device_id: Option<String>,
    },
    #[serde(rename = "metrics.catalog")]
    MetricsCatalog,
    #[serde(rename = "metrics.devices.list")]
    MetricsDevicesList {
        #[serde(default)]
        source: Option<String>,
    },
    #[serde(rename = "metrics.devices.upsert")]
    MetricsDevicesUpsert(::domain::metrics::SourceDeviceUpsert),
    #[serde(rename = "objects.volume")]
    EstimateDataVolume { scopes: Vec<DataVolumeScope> },
    #[serde(rename = "time.running")]
    ListRunningTimeEntries {
        #[serde(default)]
        source: Option<String>,
    },
    #[serde(rename = "objects.get")]
    GetObject { id: String },
    #[serde(rename = "objects.snapshot")]
    GetObjectWriteSnapshot { id: String },
    #[serde(rename = "objects.conflicts")]
    TaskMergeConflicts {
        #[serde(rename = "objectId")]
        object_id: String,
        unit: ::domain::task_merge::TaskMergeUnit,
    },
    #[serde(rename = "objects.merge")]
    TaskMergeAppend {
        #[serde(rename = "mergeOperation")]
        merge_operation: ::domain::task_merge::TaskMergeOperation,
        #[serde(default, rename = "expectedConflictDigest")]
        expected_conflict_digest: Option<String>,
    },
    #[serde(rename = "objects.crdt.enroll")]
    CrdtEnroll {
        #[serde(rename = "objectId")]
        object_id: String,
        #[serde(default, rename = "typeId")]
        type_id: Option<String>,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "objects.crdt.put")]
    CrdtPut {
        #[serde(rename = "objectId")]
        object_id: String,
        #[serde(default, rename = "typeId")]
        type_id: Option<String>,
        mutation: ::crdt::CrdtMutation,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "objects.crdt.conflicts")]
    CrdtConflicts {
        #[serde(rename = "objectId")]
        object_id: String,
        #[serde(default, rename = "typeId")]
        type_id: Option<String>,
    },
    #[serde(rename = "objects.crdt.resolve")]
    CrdtResolve(CrdtResolveParams),
    #[serde(rename = "objects.upsert")]
    UpsertObject {
        object: MundusCoreObjectWrite,
        #[serde(default, rename = "expectedSnapshot")]
        expected_snapshot: Option<ObjectWriteSnapshot>,
        #[serde(default, rename = "operationId")]
        operation_id: Option<String>,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "objects.batch")]
    UpsertObjectsBatch {
        objects: Vec<MundusCoreObjectWrite>,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "objects.delete")]
    DeleteObject {
        id: String,
        #[serde(default, rename = "expectedSnapshot")]
        expected_snapshot: Option<ObjectWriteSnapshot>,
        #[serde(default, rename = "operationId")]
        operation_id: Option<String>,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "types.list")]
    TypesList,
    #[serde(rename = "types.get")]
    TypesGet {
        #[serde(rename = "typeId")]
        type_id: String,
        #[serde(default)]
        version: Option<String>,
    },
    #[serde(rename = "types.versions")]
    TypesListVersions {
        #[serde(rename = "typeId")]
        type_id: String,
    },
    #[serde(rename = "types.alias")]
    TypesResolveAlias { alias: String },
    /// Register an application-owned type from a bare JSON schema. A new
    /// version must be an additive schema change.
    #[serde(rename = "types.register")]
    TypesRegister {
        #[serde(rename = "typeId")]
        type_id: String,
        version: String,
        schema: Value,
        #[serde(default)]
        name: Option<String>,
        #[serde(default, rename = "appId")]
        app_id: Option<String>,
    },
    #[serde(rename = "links.list")]
    ListObjectLinks,
    #[serde(rename = "links.upsert")]
    UpsertObjectLink {
        object_link: ObjectLink,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "links.batch")]
    UpsertObjectLinksBatch {
        object_links: Vec<ObjectLink>,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "links.delete")]
    DeleteObjectLink {
        id: String,
        #[serde(default)]
        device_id: Option<String>,
    },
    /// Move a link to a new target in one transaction: delete every other link
    /// with the same source and link_type, then upsert `object_link`.
    #[serde(rename = "links.replace")]
    ReplaceObjectLink {
        object_link: ObjectLink,
        #[serde(default)]
        device_id: Option<String>,
    },
    #[serde(rename = "kv.get")]
    GetSyncKv { key: String },
    #[serde(rename = "kv.set")]
    SetSyncKv { key: String, value: String },
    #[serde(rename = "db.clear")]
    ClearAll,

    /// SQLite Online Backup в указанный path. Source DB остаётся live —
    /// concurrent readers/writer safe. Используется db_backup scheduler
    /// в mundus-engine (раз в 24h). См. hardening proof loop 2026-05-18.
    #[serde(rename = "backup.create")]
    DbBackup { dest_path: String },

    /// privileged snapshot ops над Core-owned `<db_dir>/backups/`; `backup_id`
    /// — только basename (см. `db::validate_snapshot_id`), без произвольных путей.
    /// Restore — SQLite Online Backup API в live conn под `BACKUP_GATE` + глобальным
    /// DB mutex. См. `.agent/tasks/2026-09-15-ark-snapshot-restore-rpc/`.
    #[serde(rename = "backup.list")]
    DbBackupList,
    #[serde(rename = "backup.check")]
    DbBackupValidate { backup_id: String },
    #[serde(rename = "backup.restore")]
    DbBackupRestore { backup_id: String },
    #[serde(rename = "storage.breakdown")]
    StorageBreakdown,
    #[serde(rename = "files.cleanup")]
    CleanupContentFiles,
    /// один батч компакции `usage_sync_log` (правило — в
    /// Компактор usage-журнала находится в
    /// `::store::usage_sync_log`). Engine maintenance loop вызывает его
    /// повторно: каждый вызов — короткая транзакция ≤ batch_limit строк,
    /// worker остаётся отзывчивым между батчами.
    #[serde(rename = "usage.log.compact")]
    CompactUsageSyncLog {
        #[serde(default)]
        older_than_days: Option<i64>,
        #[serde(default)]
        batch_limit: Option<i64>,
        /// The device id our own usage writes are stamped with — own refs
        /// are bounded by the journal head; anything else is bounded by our
        /// contiguous cursor (rule 3 in `::store::usage_sync_log`).
        #[serde(default)]
        device_id: Option<String>,
    },

    // --- Sync ops (new) ---
    #[serde(rename = "sync.start")]
    StartSync(StartSyncParams),
    #[serde(rename = "sync.stop")]
    StopSync,
    #[serde(rename = "sync.broadcast")]
    BroadcastChange { entity: SyncEntity },
    #[serde(rename = "sync.peers")]
    GetConnectedPeers,
    #[serde(rename = "sync.snapshot")]
    GetSyncSnapshot,
    /// Ask a paired peer for its status over the management wire protocol
    /// (v1 allowlist: `status`). `operation` is optional and defaults to
    /// `status`; anything outside the allowlist is refused before a frame
    /// is sent. The result is always a value envelope — `ok: true` with the
    /// status payload, or `ok: false` with a stable error code.
    #[serde(rename = "sync.node.status")]
    NodeStatus {
        node: String,
        /// Optional operation override (defaults to `status`); the wire key
        /// is `op` because `operation` is the envelope's internal tag.
        #[serde(default)]
        op: Option<String>,
    },
    /// Run one allowlisted management operation against a paired peer over
    /// the management wire protocol (see `crate::sync_session::mgmt`).
    /// `op` is the wire operation id and `params` the closed parameter bag;
    /// both are validated per operation before any frame is sent. The result
    /// is always a value envelope — `ok: true` with the result payloads, or
    /// `ok: false` with a stable error code.
    #[serde(rename = "sync.node.op")]
    NodeOp {
        node: String,
        op: String,
        #[serde(default)]
        params: ::domain::sync_contracts::wire::MgmtParamsWire,
    },
    #[serde(rename = "sync.policy.get")]
    SyncPolicyGet,
    #[serde(rename = "sync.policy.set")]
    SyncPolicySet {
        #[serde(rename = "profileId")]
        profile_id: String,
        name: String,
        active: bool,
        #[serde(default, rename = "expectedRevision")]
        expected_revision: Option<i64>,
        rules: Vec<SyncPolicyRuleInput>,
    },
    #[serde(rename = "devices.snapshot")]
    DeviceRegistrySnapshot,
    #[serde(rename = "devices.rename")]
    DeviceRegistryRename {
        target_device_id: ::domain::device_registry::DeviceId,
        display_name: ::domain::device_registry::DisplayName,
    },
    #[serde(rename = "devices.disable")]
    DeviceRegistryDisable {
        target_device_id: ::domain::device_registry::DeviceId,
    },
    #[serde(rename = "sync.disconnect")]
    DisconnectPeer { device_id: String },
    #[serde(rename = "sync.pair.connect")]
    ConnectWithPairingCode {
        #[serde(alias = "code")]
        pairing_code: String,
        bind: SyncBind,
    },
    /// consent decisions on the receiving side. `accept_pairing`
    /// completes the handshake for a pending request; `decline_pairing`
    /// sends `pairing_rejected` and closes the connection.
    #[serde(rename = "sync.pair.accept")]
    AcceptPairing { device_id: String },
    #[serde(rename = "sync.pair.decline")]
    DeclinePairing { device_id: String },
    /// «Отмена» on the initiator (or dismissal of a terminal
    /// outcome): drops the outbound attempt and, while still pending, cuts
    /// the dialled connection.
    #[serde(rename = "sync.pair.cancel")]
    CancelPairing,
    #[serde(rename = "sync.leave")]
    LeaveSpace,
    #[serde(rename = "sync.seed.add")]
    AddSeedPeer { addresses: Vec<String> },
    #[serde(rename = "sync.addresses")]
    GetOwnAddresses {
        #[serde(default)]
        port: Option<u16>,
    },
    #[serde(rename = "sync.host")]
    GetHostDeviceName,
    /// Step 4a: fetch our iroh pairing ticket, if the running sync runtime
    /// selected the iroh transport. `null`/error otherwise (e.g. relay
    /// selected or sync not running).
    #[serde(rename = "sync.ticket")]
    GetOwnIrohTicket,
    /// explicit "show my pairing code" — escalates a loopback-bound
    /// runtime to `all_interfaces` (and the iroh transport) so the returned
    /// ticket is LAN-reachable, then returns it. This is the user action
    /// that owns the firewall prompt; `get_own_iroh_ticket` stays a passive
    /// read and never changes the bind.
    #[serde(rename = "sync.pair.show")]
    ShowPairingCode { bind: SyncBind },

    /// Test-only fault-injection op: the service worker panics on it so tests
    /// can verify that the service fails closed at the request boundary.
    #[cfg(test)]
    #[serde(rename = "test.panic")]
    TestPanic,
}
