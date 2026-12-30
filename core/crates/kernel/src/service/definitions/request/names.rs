//! The operation-name table, checked against the `Request` router by
//! `operation_names_are_lowercase_dotted_and_complete`. Kept in its own file
//! so `request.rs` stays under the source-size limit.

/// Every operation name on the wire. `Request` owns the routing — each variant
/// is its handler — so this table is checked against the router rather than
/// used by it.
#[cfg(test)]
pub(crate) const OPERATION_NAMES: &[&str] = &[
    "usage.apps.labels",
    "usage.apps.upsert",
    "usage.apps.delete",
    "usage.sessions.upsert",
    "usage.sessions.delete",
    "usage.events.upsert",
    "usage.events.delete",
    "usage.spans.upsert",
    "usage.spans.batch",
    "usage.totals",
    "usage.analytics",
    "usage.processes.recent",
    "usage.processes.search",
    "usage.summary",
    "usage.timeline",
    "usage.timeline.range",
    "objects.list",
    "objects.volume",
    "time.running",
    "objects.get",
    "objects.snapshot",
    "objects.conflicts",
    "objects.merge",
    "objects.crdt.enroll",
    "objects.crdt.put",
    "objects.crdt.conflicts",
    "objects.crdt.resolve",
    "objects.upsert",
    "objects.delete",
    "types.list",
    "types.get",
    "types.versions",
    "types.alias",
    "types.register",
    "links.list",
    "links.upsert",
    "links.delete",
    "links.replace",
    "kv.get",
    "kv.set",
    "db.clear",
    "backup.create",
    "backup.list",
    "backup.check",
    "backup.restore",
    "storage.breakdown",
    "files.cleanup",
    "usage.log.compact",
    "sync.start",
    "sync.stop",
    "sync.broadcast",
    "sync.peers",
    "sync.snapshot",
    "sync.node.status",
    "sync.node.op",
    "sync.policy.get",
    "sync.policy.set",
    "devices.snapshot",
    "devices.rename",
    "devices.disable",
    "sync.disconnect",
    "sync.pair.connect",
    "sync.pair.accept",
    "sync.pair.decline",
    "sync.pair.cancel",
    "sync.leave",
    "sync.seed.add",
    "sync.addresses",
    "sync.host",
    "sync.ticket",
    "sync.pair.show",
    "test.panic",
];

/// Legacy wire names still accepted as serde aliases. They are not part of the
/// operation surface — new callers use the dotted name from `OPERATION_NAMES` —
/// so they carry no naming rule themselves; `operation_names.rs` only checks
/// that they stay disjoint from the table and still decode.
#[cfg(test)]
pub(crate) const OPERATION_ALIASES: &[&str] = &["get_usage_analytics"];
