//! Inbox receipt identity: origin-aware keys for sequenced usage copies,
//! legacy keys everywhere else. Covers replay of databases receipted by older
//! versions, re-delivery dedup, digest protection, multi-ref application and
//! contiguous usage cursor healing.

use super::*;
use crate::committed_feed::set_inbox_state;
use crate::writer::{AuthenticatedInboundEntityError, AuthenticatedInboundEntityOutcome};
use domain::sync_storage::{entity_inbox_message_id, InboxReceiptWriteError};
use domain::types::VersionVector;

const HLC: &str = "2026-10-20T00:00:00.000Z:000001:device-a";
/// The key the pre-origin version persisted for the origin-less copy below.
const LEGACY_KEY: &str = "entity:4f1f28c4caab6ce53a3265afbe32fdfb467a70abc74bd2f286a6a3a8ff851512";
/// The origin-aware key for the seq=1 copy below.
const ORIGIN_KEY_SEQ_1: &str =
    "entity:v2:d888816fcbb47b468be33265d224dde45d302771b1ae3e8be293acf5ba254afd";

fn usage_day(seq: Option<u64>) -> SyncEntity {
    SyncEntity {
        entity_type: "usage_day".into(),
        id: "day-1".into(),
        data: serde_json::from_value(json!({
            "deviceId": "device-a",
            "day": "2026-10-20",
            "updatedAt": HLC,
            "payloadJson": {"a": [], "t": [], "s": []}
        }))
        .expect("usage day payload is an object"),
        hlc: HLC.into(),
        deleted: None,
        origin_device_id: seq.map(|_| "device-a".into()),
        origin_seq: seq,
    }
}

fn rows(connection: &Connection, sql: &str) -> i64 {
    connection
        .query_row(sql, [], |row| row.get(0))
        .expect("row count reads")
}

fn usage_cursor(connection: &Connection) -> String {
    let raw = crate::sync_kv::get_sync_kv(connection, crate::VERSION_VECTOR_KEY)
        .expect("version vector reads")
        .unwrap_or_default();
    let vector: VersionVector = serde_json::from_str(&raw).expect("version vector parses");
    vector.get("@usage:device-a").cloned().unwrap_or_default()
}

fn apply(
    connection: &mut Connection,
    entity: &SyncEntity,
) -> Result<
    AuthenticatedInboundEntityOutcome,
    StoreTransactionFailure<AuthenticatedInboundEntityError>,
> {
    let message_id = entity_inbox_message_id("device-a", entity);
    SqliteWriter::apply_authenticated_inbound_entity_on_connection(
        connection,
        write(entity, &message_id),
        entity.clone(),
    )
}

fn expect_digest_mismatch(failure: StoreTransactionFailure<AuthenticatedInboundEntityError>) {
    match failure {
        StoreTransactionFailure::Operation(AuthenticatedInboundEntityError::Receipt(
            InboxReceiptWriteError::Inbox(message),
        )) => assert_eq!(message, "sync_inbox_identity_digest_mismatch"),
        other => panic!("expected a digest mismatch, got {other:?}"),
    }
}

#[test]
fn receipts_written_with_the_legacy_key_keep_working() {
    let (_database, mut connection) = database();
    let entity = usage_day(None);
    // An origin-less usage copy keeps the pre-origin key, byte for byte.
    assert_eq!(entity_inbox_message_id("device-a", &entity), LEGACY_KEY);

    // The old database: the previous version receipted and applied this copy.
    let payload = serde_json::to_string(&entity).expect("entity serializes");
    receive_inbox_payload(&connection, "device-a", LEGACY_KEY, &payload)
        .expect("legacy receipt persists");
    set_inbox_state(&connection, "device-a", LEGACY_KEY, InboxState::Applied)
        .expect("legacy receipt marks applied");

    // Re-delivery through the current path honors the old receipt: no
    // mismatch, no second receipt row.
    let outcome = apply(&mut connection, &entity).expect("legacy receipt is honored");
    assert_eq!(outcome.state, InboxState::Applied);
    assert_eq!(outcome.outcome, InboundApplyOutcome::Applied);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 1);

    // The digest guard still refuses a different body under the same old key.
    let mut tampered = usage_day(None);
    tampered.data.insert("day".into(), json!("2026-10-21"));
    assert_eq!(entity_inbox_message_id("device-a", &tampered), LEGACY_KEY);
    let failure = apply(&mut connection, &tampered).expect_err("tampered body is refused");
    expect_digest_mismatch(failure);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 1);
}

#[test]
fn multi_ref_usage_copies_apply_under_distinct_receipt_keys() {
    let (_database, mut connection) = database();
    let first = usage_day(Some(1));
    let second = usage_day(Some(2));
    let third = usage_day(Some(3));
    // Every ref copy of the same (id, hlc) gets its own receipt key.
    assert_eq!(
        entity_inbox_message_id("device-a", &first),
        ORIGIN_KEY_SEQ_1
    );
    assert_ne!(
        entity_inbox_message_id("device-a", &first),
        entity_inbox_message_id("device-a", &second)
    );

    // All copies apply: the first mutates, the rest dedup through the hlc
    // guard while still recording their ref. No digest mismatch anywhere.
    for (entity, expected) in [
        (&first, InboundApplyOutcome::Applied),
        (&second, InboundApplyOutcome::Stale),
        (&third, InboundApplyOutcome::Stale),
    ] {
        let outcome = apply(&mut connection, entity).expect("ref copy applies");
        assert_eq!(outcome.outcome, expected);
        assert_eq!(outcome.state, InboxState::Applied);
    }
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 3);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_sync_log"), 3);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_days"), 1);

    // Re-delivery of the same copy is a no-op: no new receipt, ref or feed
    // entry, no duplicate entity row.
    let feed_before = rows(&connection, "SELECT COUNT(*) FROM ark_committed_feed");
    let outcome = apply(&mut connection, &first).expect("re-delivery deduplicates");
    assert_eq!(outcome.state, InboxState::Applied);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 3);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_sync_log"), 3);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_days"), 1);
    assert_eq!(
        rows(&connection, "SELECT COUNT(*) FROM ark_committed_feed"),
        feed_before
    );

    // The digest guard still refuses a different body under the same key.
    let mut tampered = usage_day(Some(1));
    tampered.data.insert("day".into(), json!("2026-10-21"));
    assert_eq!(
        entity_inbox_message_id("device-a", &tampered),
        ORIGIN_KEY_SEQ_1
    );
    let failure = apply(&mut connection, &tampered).expect_err("tampered body is refused");
    expect_digest_mismatch(failure);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 3);
}

#[test]
fn contiguous_usage_cursor_heals_when_the_missing_seq_arrives() {
    let (_database, mut connection) = database();
    let first = usage_day(Some(1));
    let second = usage_day(Some(2));
    let third = usage_day(Some(3));

    apply(&mut connection, &first).expect("seq 1 applies");
    assert_eq!(usage_cursor(&connection), "1");

    // Seq 3 arrives while seq 2 is still missing: the ref is recorded but
    // the contiguous cursor cannot pass the hole.
    apply(&mut connection, &third).expect("seq 3 records behind the hole");
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_sync_log"), 2);
    assert_eq!(usage_cursor(&connection), "1");

    // The missing copy closes the hole and the cursor walks forward.
    apply(&mut connection, &second).expect("seq 2 closes the hole");
    assert_eq!(usage_cursor(&connection), "3");
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_sync_log"), 3);
}

/// The real upgrade transition: a database receipted by the old binary holds
/// the seq=1 copy under the LEGACY key (the old key ignored origin), already
/// applied with its ref, feed entry and cursor. The new binary redelivers that
/// copy under its v2 key and then delivers seq=2: no duplicate application, no
/// duplicate ref or feed rows, and the contiguous cursor advances past both
/// seqs. The orphaned legacy receipt stays in place by design (no mass
/// cleanup); it simply never matches a new delivery again.
#[test]
fn upgrade_transition_from_a_legacy_receipted_database() {
    let (_database, mut connection) = database();
    let first = usage_day(Some(1));
    let second = usage_day(Some(2));
    let first_payload = serde_json::to_string(&first).expect("entity serializes");

    // What the old binary persisted for the seq=1 delivery: the entity row,
    // its version, the ref, the head, the cursor, the feed entry, and the
    // receipt under the legacy key (which ignored origin).
    crate::usage::upsert_usage_day(
        &connection,
        &domain::types::UsageDay {
            id: "day-1".into(),
            device_id: "device-a".into(),
            day: "2026-10-20".into(),
            payload_json: json!({"a": [], "t": [], "s": []}),
            updated_at: HLC.into(),
        },
    )
    .expect("usage day row seeds");
    connection
        .execute(
            "INSERT INTO usage_sync_versions(entity_type, entity_id, hlc) \
             VALUES ('usage_day', 'day-1', ?1)",
            [HLC],
        )
        .expect("usage version seeds");
    connection
        .execute(
            "INSERT INTO usage_sync_log(device_id, seq, entity_type, entity_id, hlc, deleted) \
             VALUES ('device-a', 1, 'usage_day', 'day-1', ?1, 0)",
            [HLC],
        )
        .expect("usage ref seeds");
    connection
        .execute(
            "INSERT INTO usage_sync_heads(device_id, max_seq) VALUES ('device-a', 1)",
            [],
        )
        .expect("usage head seeds");
    crate::sync_kv::set_sync_kv(
        &connection,
        crate::VERSION_VECTOR_KEY,
        "{\"@usage:device-a\":\"1\"}",
    )
    .expect("cursor seeds");
    crate::committed_feed::append_committed_change(
        &connection,
        "usage_day",
        "day-1",
        HLC,
        false,
        Some("device-a"),
        Some(1),
    )
    .expect("feed entry seeds");
    receive_inbox_payload(&connection, "device-a", LEGACY_KEY, &first_payload)
        .expect("legacy receipt seeds");
    set_inbox_state(&connection, "device-a", LEGACY_KEY, InboxState::Applied)
        .expect("legacy receipt marks applied");
    assert_eq!(usage_cursor(&connection), "1");

    // Redelivery of the same copy now derives the v2 key: it passes through
    // the hlc guard (Stale) without duplicating the row, the ref or the feed.
    let redelivered = apply(&mut connection, &first).expect("v2 redelivery applies");
    assert_eq!(redelivered.outcome, InboundApplyOutcome::Stale);
    assert_eq!(redelivered.state, InboxState::Applied);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_days"), 1);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_sync_log"), 1);
    assert_eq!(
        rows(&connection, "SELECT COUNT(*) FROM ark_committed_feed"),
        1
    );
    assert_eq!(usage_cursor(&connection), "1");
    // One new receipt under the v2 key; the legacy receipt is orphaned by design.
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 2);
    // Re-redelivery under the same v2 key is a pure no-op.
    let again = apply(&mut connection, &first).expect("same-key redelivery dedups");
    assert_eq!(again.state, InboxState::Applied);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 2);

    // The next ref copy gets its own key, records its ref and advances the
    // contiguous cursor past both seqs.
    let second_copy = apply(&mut connection, &second).expect("seq 2 applies");
    assert_eq!(second_copy.outcome, InboundApplyOutcome::Stale);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_sync_log"), 2);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM usage_days"), 1);
    assert_eq!(
        rows(&connection, "SELECT COUNT(*) FROM ark_committed_feed"),
        1
    );
    assert_eq!(usage_cursor(&connection), "2");
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 3);
}
