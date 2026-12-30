//! Two databases exchanging a legacy (0.1.0-era) bootstrap snapshot over the
//! task-merge wire: the sender serves the original form, the receiver stores
//! it unchanged and projects the object onto the live version, and later
//! operations keep flowing.

use super::super::{
    acknowledge_task_merge_outbound_batch, apply_inbound_task_merge_batch, check_bootstrap,
    check_operation, persist_bootstrap, persist_operation, prepare_task_merge_outbound_batch,
    TaskMergeBootstrapCheck, TaskMergeOperationCheck, TaskMergeOperationOrigin,
};
use domain::task_merge::{
    OperationId, TaskMergeBootstrap, TaskMergeOperation, TaskMergeUnit, TaskMergeValue,
};
use domain::task_merge_sync::TaskMergeJournalRecord;
use domain::types::{MundusCoreObject, ObjectLink};
use rusqlite::Connection;
use serde_json::json;

/// The snapshot exactly as an engine before the 0.2.0-only release wrote it.
fn legacy_bootstrap() -> TaskMergeBootstrap {
    TaskMergeBootstrap {
        id: OperationId::parse("10000000000000000000000000000000").expect("valid id"),
        object: MundusCoreObject {
            id: "task-1".into(),
            type_id: "core.task".into(),
            type_version: "0.1.0".into(),
            title: "Task".into(),
            content_json: json!({"type": "doc", "content": []}),
            props_json: json!({
                "state": {"kind": "open", "at": null},
                "planning": {"kind": "inbox", "period": "any", "date": null},
                "deadline": null, "reminders": [], "recurrence": null,
                "priority": "none", "checklist": []
            }),
            created_at: "2026-10-17T00:00:00Z".into(),
            updated_at: "2026-10-17T00:00:00Z".into(),
            deleted_at: None,
        },
        links: vec![ObjectLink {
            id: "link-1".into(),
            source_object_id: "task-1".into(),
            target_object_id: "project-1".into(),
            link_type: "task.project".into(),
            created_at: "2026-10-17T00:00:00Z".into(),
        }],
        source_hlc: "2026-10-28T21:44:25.483Z:000000:ark-core-rpc-local".into(),
        baseline_ids: TaskMergeUnit::ALL
            .iter()
            .enumerate()
            .map(|(index, unit)| {
                (
                    *unit,
                    OperationId::parse(format!("{:032x}", index + 1)).expect("valid id"),
                )
            })
            .collect(),
    }
}

fn initialized(path: &str) -> Connection {
    let connection = crate::open::open_db(path).expect("database opens");
    crate::open::init_schema(&connection).expect("schema initializes");
    crate::objects::upsert_object(
        &connection,
        &MundusCoreObject {
            id: "project-1".into(),
            type_id: "core.project".into(),
            type_version: "0.1.0".into(),
            title: "Project".into(),
            content_json: json!({"type": "doc", "content": []}),
            props_json: json!({}),
            created_at: "2026-10-17T00:00:00Z".into(),
            updated_at: "2026-10-17T00:00:00Z".into(),
            deleted_at: None,
        },
    )
    .expect("target project seeds");
    connection
}

#[test]
fn two_databases_exchange_a_legacy_bootstrap_and_later_operations() {
    let directory = crate::test_support::test_temp_dir().expect("temporary directory");
    let path_a = directory.path().join("a.db");
    let path_a = path_a.to_str().expect("path is UTF-8");
    let path_b = directory.path().join("b.db");
    let path_b = path_b.to_str().expect("path is UTF-8");
    let mut connection_a = initialized(path_a);
    let mut connection_b = initialized(path_b);
    let identity = domain::sync_policy::default_sync_policy_identity();
    let legacy = legacy_bootstrap();

    // A holds the bootstrap exactly as the old engine wrote it.
    {
        let transaction = connection_a.transaction().expect("transaction begins");
        let checked = check_bootstrap(&transaction, &legacy).expect("legacy bootstrap checks");
        let prepared = match checked {
            TaskMergeBootstrapCheck::New(prepared) => prepared,
            TaskMergeBootstrapCheck::Replay => panic!("unexpected replay"),
        };
        persist_bootstrap(&transaction, prepared).expect("legacy bootstrap persists");
        transaction.commit().expect("transaction commits");
    }

    // A prepares the first outbound batch for B: the bootstrap in its
    // original form.
    let first_batch = {
        let transaction = connection_a.transaction().expect("transaction begins");
        let batch = prepare_task_merge_outbound_batch(&transaction, "device-b", &identity, 100)
            .expect("batch prepares")
            .expect("journal has entries");
        transaction.commit().expect("transaction commits");
        batch
    };
    assert_eq!(first_batch.through_position, 1);
    assert_eq!(first_batch.entries.len(), 1);
    match &first_batch.entries[0].record {
        TaskMergeJournalRecord::Bootstrap(served) => {
            assert_eq!(
                served.object.type_version, "0.1.0",
                "the original form goes on the wire"
            );
        }
        _ => panic!("expected a bootstrap record"),
    }

    // B admits A and applies the batch.
    {
        let transaction = connection_b.transaction().expect("transaction begins");
        transaction
            .execute(
                "INSERT INTO device_registry_projection(
                    device_id, signing_public_key, key_epoch, admission_epoch, disabled_event_id
                 ) VALUES ('device-a', ?1, 1, 1, NULL)",
                [vec![0xAB_u8; 32]],
            )
            .expect("peer admission inserts");
        let ack = apply_inbound_task_merge_batch(
            &transaction,
            "device-a",
            "device-b",
            &identity,
            &first_batch,
        )
        .expect("legacy batch applies");
        assert_eq!(ack.through_position, 1);
        assert!(!ack.replayed);
        transaction.commit().expect("transaction commits");
    }

    // B stored the bootstrap in its original form, verifying against the
    // original digest...
    let (json, digest): (String, String) = connection_b
        .query_row(
            "SELECT bootstrap_json, payload_sha256 FROM task_merge_bootstraps",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("bootstrap row reads");
    let stored: TaskMergeBootstrap = serde_json::from_str(&json).expect("stored json parses");
    assert_eq!(stored.object.type_version, "0.1.0");
    assert_eq!(stored.id, legacy.id);
    crate::task_merge::verify_bootstrap_payload(stored, &json, &digest)
        .expect("original form still verifies on the receiver");

    // ...while the projected object landed on the live version, with links,
    // baseline operations and the remote revision intact.
    let version: String = connection_b
        .query_row(
            "SELECT type_version FROM objects WHERE id = 'task-1'",
            [],
            |row| row.get(0),
        )
        .expect("object reads");
    assert_eq!(version, "0.2.0");
    let link_count: i64 = connection_b
        .query_row(
            "SELECT COUNT(*) FROM object_links WHERE source_object_id = 'task-1'",
            [],
            |row| row.get(0),
        )
        .expect("link count reads");
    assert_eq!(link_count, 1);
    let operation_count: i64 = connection_b
        .query_row("SELECT COUNT(*) FROM task_merge_operations", [], |row| {
            row.get(0)
        })
        .expect("operation count reads");
    assert_eq!(operation_count as usize, TaskMergeUnit::ALL.len());
    let revision: String = connection_b
        .query_row(
            "SELECT hlc FROM object_sync_versions WHERE object_id = 'task-1'",
            [],
            |row| row.get(0),
        )
        .expect("revision reads");
    assert_eq!(revision, legacy.source_hlc);

    // New changes after: A acknowledges the first batch and appends an
    // operation on top of the baseline title head.
    {
        let transaction = connection_a.transaction().expect("transaction begins");
        acknowledge_task_merge_outbound_batch(
            &transaction,
            "device-b",
            &identity,
            &first_batch.batch_id,
            1,
        )
        .expect("first batch acknowledged");
        let baseline_title =
            OperationId::parse("00000000000000000000000000000001").expect("valid id");
        let operation = TaskMergeOperation {
            id: OperationId::parse("00000000000000000000000000000011").expect("valid id"),
            object_id: "task-1".into(),
            unit: TaskMergeUnit::Title,
            parents: vec![baseline_title],
            observed_heads: Vec::new(),
            hlc: None,
            value: TaskMergeValue::Field(json!("Renamed")),
        };
        let checked = check_operation(
            &transaction,
            &operation,
            None,
            TaskMergeOperationOrigin::Local,
        )
        .expect("operation checks");
        let prepared = match checked {
            TaskMergeOperationCheck::New(prepared) => prepared,
            TaskMergeOperationCheck::Replay(_) => panic!("unexpected replay"),
        };
        persist_operation(&transaction, prepared).expect("operation persists");
        transaction.commit().expect("transaction commits");
    }

    // A prepares the next batch and B applies it.
    let second_batch = {
        let transaction = connection_a.transaction().expect("transaction begins");
        let batch = prepare_task_merge_outbound_batch(&transaction, "device-b", &identity, 100)
            .expect("batch prepares")
            .expect("journal has new entries");
        transaction.commit().expect("transaction commits");
        batch
    };
    assert_eq!(second_batch.after_position, 1);
    assert_eq!(second_batch.through_position, 2);
    {
        let transaction = connection_b.transaction().expect("transaction begins");
        let ack = apply_inbound_task_merge_batch(
            &transaction,
            "device-a",
            "device-b",
            &identity,
            &second_batch,
        )
        .expect("second batch applies");
        assert_eq!(ack.through_position, 2);
        transaction.commit().expect("transaction commits");
    }
    let arrived: i64 = connection_b
        .query_row(
            "SELECT COUNT(*) FROM task_merge_operations
             WHERE operation_id = '00000000000000000000000000000011'",
            [],
            |row| row.get(0),
        )
        .expect("operation count reads");
    assert_eq!(
        arrived, 1,
        "the new operation arrived after the legacy bootstrap"
    );
}

/// A remote operation changes the object without a committed feed entry: only
/// the task merge journal records it.
#[test]
fn a_file_reference_delivered_by_task_merge_is_found_among_changed_objects() {
    let directory = crate::test_support::test_temp_dir().expect("temporary directory");
    let path = |name: &str| directory.path().join(name).to_string_lossy().into_owned();
    let mut connection_a = initialized(&path("a.db"));
    let mut connection_b = initialized(&path("b.db"));
    let identity = domain::sync_policy::default_sync_policy_identity();
    connection_b
        .execute(
            "INSERT INTO device_registry_projection(
                device_id, signing_public_key, key_epoch, admission_epoch, disabled_event_id
             ) VALUES ('device-a', ?1, 1, 1, NULL)",
            [vec![0xAB_u8; 32]],
        )
        .expect("peer admission inserts");
    let deliver = |connection_a: &mut Connection, connection_b: &mut Connection| {
        let transaction = connection_a.transaction().expect("transaction begins");
        let batch = prepare_task_merge_outbound_batch(&transaction, "device-b", &identity, 100)
            .expect("batch prepares")
            .expect("journal has entries");
        acknowledge_task_merge_outbound_batch(
            &transaction,
            "device-b",
            &identity,
            &batch.batch_id,
            batch.through_position,
        )
        .expect("batch acknowledged");
        transaction.commit().expect("transaction commits");
        let transaction = connection_b.transaction().expect("transaction begins");
        apply_inbound_task_merge_batch(&transaction, "device-a", "device-b", &identity, &batch)
            .expect("batch applies");
        transaction.commit().expect("transaction commits");
    };

    let transaction = connection_a.transaction().expect("transaction begins");
    let TaskMergeBootstrapCheck::New(prepared) =
        check_bootstrap(&transaction, &legacy_bootstrap()).expect("bootstrap checks")
    else {
        panic!("unexpected replay");
    };
    persist_bootstrap(&transaction, prepared).expect("bootstrap persists");
    transaction.commit().expect("transaction commits");
    deliver(&mut connection_a, &mut connection_b);
    let (found, cursor, _) =
        crate::content_files::referenced_files(&connection_b, None).expect("full scan");
    assert!(found.is_empty());

    let operation = TaskMergeOperation {
        id: OperationId::parse("00000000000000000000000000000012").expect("valid id"),
        object_id: "task-1".into(),
        unit: TaskMergeUnit::Content,
        parents: vec![OperationId::parse(format!("{:032x}", 2)).expect("valid id")],
        observed_heads: Vec::new(),
        hlc: None,
        value: TaskMergeValue::Field(json!({"type": "doc", "content": [
            {"type": "image", "attrs": {"src": format!("mundus://image/{}", "a".repeat(64))}}
        ]})),
    };
    let transaction = connection_a.transaction().expect("transaction begins");
    let TaskMergeOperationCheck::New(prepared) = check_operation(
        &transaction,
        &operation,
        None,
        TaskMergeOperationOrigin::Local,
    )
    .expect("operation checks") else {
        panic!("unexpected replay");
    };
    persist_operation(&transaction, prepared).expect("operation persists");
    transaction.commit().expect("transaction commits");
    deliver(&mut connection_a, &mut connection_b);

    let (found, _, full) = crate::content_files::referenced_files(&connection_b, Some(cursor))
        .expect("changed objects");
    assert!(!full);
    assert_eq!(found.len(), 1);
}
