//! Bootstrap snapshots in the legacy form: what an engine before the
//! 0.2.0-only release wrote (object type version 0.1.0), and how every
//! read and apply path treats such a snapshot today.

use super::super::{
    apply_inbound_bootstrap, canonical_bootstrap, check_bootstrap, persist_bootstrap,
    read_journal_page, verify_bootstrap_payload, TaskMergeBootstrapCheck, TaskMergeStoreError,
};
use super::{bootstrap, canonical_operation, connection, operation};
use domain::task_merge::{OperationId, TaskMergeBootstrap, TaskMergeUnit};
use domain::task_merge_sync::TaskMergeJournalRecord;
use rusqlite::Connection;

/// The snapshot exactly as an engine before the 0.2.0-only release wrote it:
/// the object carries the type version that was live when it was written.
fn legacy_bootstrap() -> TaskMergeBootstrap {
    let mut bootstrap = bootstrap();
    bootstrap.object.type_version = "0.1.0".into();
    bootstrap.source_hlc = "2026-10-28T21:44:25.483Z:000000:ark-core-rpc-local".into();
    bootstrap
}

fn persist_legacy_bootstrap(connection: &Connection) -> TaskMergeBootstrap {
    let bootstrap = legacy_bootstrap();
    let checked = check_bootstrap(connection, &bootstrap).expect("legacy bootstrap checks");
    let prepared = match checked {
        TaskMergeBootstrapCheck::New(prepared) => prepared,
        TaskMergeBootstrapCheck::Replay => panic!("new legacy bootstrap unexpectedly replays"),
    };
    let canonical = prepared.bootstrap().clone();
    persist_bootstrap(connection, prepared).expect("legacy bootstrap persists");
    canonical
}

fn insert_operation_row(connection: &Connection, id: &str) {
    let mut operation = operation();
    operation.id = OperationId::parse(id).expect("valid id");
    let (operation, json, digest) =
        canonical_operation(operation).expect("operation canonicalizes");
    let unit = serde_json::to_string(&operation.unit).expect("unit serializes");
    connection
        .execute(
            "INSERT INTO task_merge_operations(
                operation_id, object_id, unit, operation_json, payload_sha256
             ) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                operation.id.as_str(),
                operation.object_id,
                unit,
                json,
                digest
            ],
        )
        .expect("operation row inserts");
    connection
        .execute(
            "INSERT INTO task_merge_journal(record_kind, record_id) VALUES ('operation', ?1)",
            [operation.id.as_str()],
        )
        .expect("journal entry inserts");
}

fn insert_corrupt_bootstrap_row(connection: &Connection) {
    let legacy = legacy_bootstrap();
    let (_, json, _) = canonical_bootstrap(legacy.clone()).expect("legacy canonicalizes");
    connection
        .execute(
            "INSERT INTO task_merge_bootstraps(
                bootstrap_id, object_id, bootstrap_json, payload_sha256
             ) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![legacy.id.as_str(), legacy.object.id, json, "0".repeat(64)],
        )
        .expect("corrupt bootstrap row inserts");
    connection
        .execute(
            "INSERT INTO task_merge_journal(record_kind, record_id) VALUES ('bootstrap', ?1)",
            [legacy.id.as_str()],
        )
        .expect("corrupt journal entry inserts");
}

#[test]
fn journal_page_serves_a_legacy_bootstrap_in_its_original_form() {
    let mut connection = connection();
    let transaction = connection.transaction().expect("transaction begins");
    let canonical = persist_legacy_bootstrap(&transaction);

    let page = read_journal_page(&transaction, 0, 1, 100).expect("legacy page reads");
    assert_eq!(page.through_position, 1);
    assert_eq!(page.entries.len(), 1);
    match &page.entries[0].record {
        TaskMergeJournalRecord::Bootstrap(stored) => {
            assert_eq!(stored.id, canonical.id);
            assert_eq!(stored.object.type_version, "0.1.0");
            assert_eq!(stored.source_hlc, canonical.source_hlc);
        }
        _ => panic!("expected a bootstrap record"),
    }
    transaction.commit().expect("transaction commits");
}

#[test]
fn verify_bootstrap_payload_accepts_the_legacy_form_with_its_original_digest() {
    let bootstrap = legacy_bootstrap();
    let (canonical, json, digest) =
        canonical_bootstrap(bootstrap.clone()).expect("legacy bootstrap canonicalizes");
    let verified =
        verify_bootstrap_payload(canonical, &json, &digest).expect("original digest verifies");
    assert_eq!(verified.object.type_version, "0.1.0");

    let corrupted = verify_bootstrap_payload(bootstrap, &json, &"0".repeat(64));
    assert!(matches!(
        corrupted,
        Err(TaskMergeStoreError::Invalid(ref error))
            if error == "task_merge_bootstrap_payload_mismatch"
    ));
}

#[test]
fn inbound_legacy_bootstrap_projects_the_live_version_and_keeps_the_original_form() {
    let mut connection = connection();
    let transaction = connection.transaction().expect("transaction begins");
    let incoming = legacy_bootstrap();

    assert!(!apply_inbound_bootstrap(&transaction, &incoming).expect("legacy bootstrap applies"));

    // The projected object lands on the live version with its props intact.
    let stored = crate::objects::get_object(&transaction, "task-1")
        .expect("object reads")
        .expect("object exists");
    assert_eq!(stored.type_version, "0.2.0");
    assert_eq!(stored.props_json, incoming.object.props_json);
    assert_eq!(stored.title, incoming.object.title);

    // The stored bootstrap keeps its original form, identity, links and digest.
    let (json, digest): (String, String) = transaction
        .query_row(
            "SELECT bootstrap_json, payload_sha256 FROM task_merge_bootstraps",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("bootstrap row reads");
    let reparsed: TaskMergeBootstrap = serde_json::from_str(&json).expect("stored json parses");
    assert_eq!(reparsed.id, incoming.id);
    assert_eq!(reparsed.object.type_version, "0.1.0");
    assert_eq!(reparsed.baseline_ids, incoming.baseline_ids);
    assert_eq!(reparsed.links, incoming.links);
    assert_eq!(reparsed.source_hlc, incoming.source_hlc);
    let (_, _, recomputed) =
        canonical_bootstrap(reparsed).expect("stored form still canonicalizes");
    assert_eq!(
        recomputed, digest,
        "stored digest still matches the stored form"
    );

    // Baseline operations and links survive the projection.
    let operation_count: i64 = transaction
        .query_row("SELECT COUNT(*) FROM task_merge_operations", [], |row| {
            row.get(0)
        })
        .expect("operation count reads");
    assert_eq!(operation_count as usize, TaskMergeUnit::ALL.len());
    let link_count: i64 = transaction
        .query_row("SELECT COUNT(*) FROM object_links", [], |row| row.get(0))
        .expect("link count reads");
    assert_eq!(link_count, 1);
    transaction.commit().expect("transaction commits");
}

#[test]
fn inbound_legacy_bootstrap_matches_an_object_this_engine_already_migrated() {
    let mut connection = connection();
    let transaction = connection.transaction().expect("transaction begins");
    // The objects table already holds the live-version projection (the startup
    // migration ran), while the incoming bootstrap still carries 0.1.0.
    let mut live = legacy_bootstrap();
    live.object.type_version = "0.2.0".into();
    crate::objects::upsert_object(&transaction, &live.object).expect("live object upserts");
    for link in &live.links {
        crate::objects::upsert_object_link(&transaction, link).expect("live link upserts");
    }

    assert!(!apply_inbound_bootstrap(&transaction, &legacy_bootstrap())
        .expect("legacy bootstrap matches the migrated object"));
    transaction.commit().expect("transaction commits");
}

#[test]
fn one_unreadable_bootstrap_does_not_block_the_other_journal_entries() {
    let mut connection = connection();
    let transaction = connection.transaction().expect("transaction begins");
    insert_operation_row(&transaction, "00000000000000000000000000000001");
    insert_corrupt_bootstrap_row(&transaction);
    insert_operation_row(&transaction, "00000000000000000000000000000002");

    let page = read_journal_page(&transaction, 0, 3, 100).expect("page reads past the bad row");
    assert_eq!(page.through_position, 3);
    let positions = page
        .entries
        .iter()
        .map(|entry| entry.position)
        .collect::<Vec<_>>();
    assert_eq!(positions, vec![1, 3], "the corrupt bootstrap is skipped");

    // The sender still builds a deliverable batch whose through position is
    // the last readable entry, so the receiver can apply it.
    let identity = domain::sync_policy::default_sync_policy_identity();
    let batch =
        domain::task_merge::build_task_merge_batch("ab".repeat(16), &identity, 0, page.entries)
            .expect("batch builds past the gap");
    assert_eq!(batch.through_position, 3);
    assert_eq!(batch.entries.len(), 2);
    transaction.commit().expect("transaction commits");
}

#[test]
fn a_page_where_every_entry_is_unreadable_still_fails_closed() {
    let mut connection = connection();
    let transaction = connection.transaction().expect("transaction begins");
    insert_corrupt_bootstrap_row(&transaction);

    let error = read_journal_page(&transaction, 0, 1, 100)
        .expect_err("a fully unreadable page fails closed");
    assert!(matches!(
        error,
        TaskMergeStoreError::Invalid(ref message)
            if message.starts_with("task_merge_journal_page_unreadable:")
    ));
    transaction.commit().expect("transaction commits");
}

#[test]
fn journal_page_skips_a_mismatched_operation_payload_and_fails_closed_when_alone() {
    let connection = connection();
    super::insert_operation(&connection, "wrong-hash");

    // The corrupt entry is skipped and logged; with nothing readable left the
    // page still fails closed, now with the page-level error.
    let error =
        read_journal_page(&connection, 0, 1, 10).expect_err("payload hash mismatch is rejected");
    assert!(matches!(
        error,
        TaskMergeStoreError::Invalid(ref error)
            if error.starts_with("task_merge_journal_page_unreadable:")
    ));

    // A readable entry behind the corrupt one is still served.
    insert_operation_row(&connection, "00000000000000000000000000000002");

    let page = read_journal_page(&connection, 0, 2, 10).expect("page reads past the bad entry");
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].position, 2);
}
