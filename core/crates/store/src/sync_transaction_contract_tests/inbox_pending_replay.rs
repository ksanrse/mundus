//! Pending inbox receipts: a receipt parked as `pending` (object arrived
//! before its type definition) must be re-attempted on re-delivery instead of
//! short-circuiting, so the delivery that already happens every sync session
//! closes the receipt once the type is known. Covers the stuck-receipt
//! scenario, digest protection, capacity interaction, and the sender-side
//! re-serve that brings the redelivery after a reconnect.

use super::*;
use crate::committed_feed::set_inbox_state;
use crate::writer::AuthenticatedInboundEntityError;
use domain::r#type::TypeRegistration;
use domain::sync_storage::InboxReceiptWriteError;

const HLC: &str = "2026-10-15T00:00:00.000Z:000001:device-a";
const TYPE_ID: &str = "future.type";
const TYPE_VERSION: &str = "1.0.0";

fn future_object(id: &str, hlc: &str) -> SyncEntity {
    let mut entity = object_entity(id, "Future object", hlc);
    entity.data.insert("typeId".into(), json!(TYPE_ID));
    entity
        .data
        .insert("typeVersion".into(), json!(TYPE_VERSION));
    entity
}

fn register_future_type(connection: &Connection) {
    crate::type_registry::register_type(
        connection,
        &TypeRegistration {
            type_id: TYPE_ID.into(),
            name: "Future".into(),
            schema_json: "{}".into(),
            ui_schema_json: "{}".into(),
            content_contract_json: "{}".into(),
            relations_json: "[]".into(),
            sync_policy_json: "{}".into(),
            version: TYPE_VERSION.into(),
            schema_hash: String::new(),
            owner_kind: "extension".into(),
            owner_id: None,
            status: "active".into(),
            base_type_id: None,
            aliases: Vec::new(),
            created_at: "2026-10-15T00:00:00.000Z".into(),
        },
    )
    .expect("type registers");
}

fn inbox_state(connection: &Connection, message_id: &str) -> String {
    connection
        .query_row(
            "SELECT state FROM sync_inbox WHERE peer_device_id = 'device-a' \
             AND message_id = ?1",
            [message_id],
            |row| row.get(0),
        )
        .expect("receipt state reads")
}

fn rows(connection: &Connection, sql: &str) -> i64 {
    connection
        .query_row(sql, [], |row| row.get(0))
        .expect("row count reads")
}

fn apply(
    connection: &mut Connection,
    entity: &SyncEntity,
    message_id: &str,
) -> Result<
    crate::writer::AuthenticatedInboundEntityOutcome,
    StoreTransactionFailure<AuthenticatedInboundEntityError>,
> {
    SqliteWriter::apply_authenticated_inbound_entity_on_connection(
        connection,
        write(entity, message_id),
        entity.clone(),
    )
}

/// The stuck-receipt scenario: the object arrived before its type, was parked
/// as pending, the type arrived later and `replay_pending_for_type` applied
/// the object without reaching the receipt. The re-delivery that every sync
/// session brings must close the receipt; nothing is deleted or cleaned.
#[test]
fn redelivery_closes_pending_receipt_after_type_arrived() {
    let (_database, mut connection) = database();
    let entity = future_object("replayed-object", HLC);

    let parked = apply(&mut connection, &entity, "msg-replay").expect("parks as pending");
    assert_eq!(parked.state, InboxState::Pending);
    assert_eq!(parked.outcome, InboundApplyOutcome::Pending);
    assert_eq!(inbox_state(&connection, "msg-replay"), "pending");
    assert_eq!(
        rows(&connection, "SELECT COUNT(*) FROM sync_pending_objects"),
        1
    );
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM objects"), 0);

    // The type definition arrives; the registry replay applies the parked
    // object but cannot reach the receipt.
    register_future_type(&connection);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM objects"), 1);
    assert_eq!(
        rows(&connection, "SELECT COUNT(*) FROM sync_pending_objects"),
        0
    );
    assert_eq!(inbox_state(&connection, "msg-replay"), "pending");

    // The re-delivery re-attempts the apply: the hlc guard dedups (Stale) and
    // the receipt closes to a terminal state.
    let closed = apply(&mut connection, &entity, "msg-replay").expect("redelivery closes");
    assert_eq!(closed.outcome, InboundApplyOutcome::Stale);
    assert_eq!(closed.state, InboxState::Applied);
    assert_eq!(inbox_state(&connection, "msg-replay"), "applied");
    // No new receipt, no duplicate object, nothing mass-deleted.
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 1);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM objects"), 1);
}

/// A pending receipt whose entity can now apply fresh (type known, object not
/// yet applied) closes with an Applied outcome, not only Stale.
#[test]
fn redelivery_closes_pending_receipt_with_fresh_apply() {
    let (_database, mut connection) = database();
    let entity = object_entity("fresh-object", "Fresh object", HLC);
    let payload = serde_json::to_string(&entity).expect("entity serializes");

    // Seed the pending receipt directly: the delivery was receipted but the
    // apply never ran (the state a rolled-back apply leaves behind).
    receive_inbox_payload(&connection, "device-a", "msg-fresh", &payload).expect("receipt seeds");
    set_inbox_state(&connection, "device-a", "msg-fresh", InboxState::Pending)
        .expect("receipt parks");
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM objects"), 0);

    let closed = apply(&mut connection, &entity, "msg-fresh").expect("redelivery applies");
    assert_eq!(closed.outcome, InboundApplyOutcome::Applied);
    assert_eq!(closed.state, InboxState::Applied);
    assert_eq!(inbox_state(&connection, "msg-fresh"), "applied");
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM objects"), 1);
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 1);
}

/// An entity whose type is still unknown keeps its pending receipt without
/// duplicating anything across repeated re-deliveries.
#[test]
fn unknown_type_stays_pending_without_duplicates() {
    let (_database, mut connection) = database();
    let entity = future_object("still-unknown", HLC);

    for _ in 0..3 {
        let outcome = apply(&mut connection, &entity, "msg-unknown").expect("stays pending");
        assert_eq!(outcome.state, InboxState::Pending);
        assert_eq!(outcome.outcome, InboundApplyOutcome::Pending);
    }
    assert_eq!(inbox_state(&connection, "msg-unknown"), "pending");
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 1);
    assert_eq!(
        rows(&connection, "SELECT COUNT(*) FROM sync_pending_objects"),
        1
    );
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM objects"), 0);
    assert_eq!(
        rows(&connection, "SELECT COUNT(*) FROM ark_committed_feed"),
        0
    );
}

/// The digest guard still refuses a different body under the same key, on a
/// pending receipt exactly as on any other.
#[test]
fn redelivery_with_tampered_body_still_refused() {
    let (_database, mut connection) = database();
    let entity = future_object("tampered-object", HLC);
    apply(&mut connection, &entity, "msg-tampered").expect("parks as pending");

    let mut tampered = entity.clone();
    tampered.data.insert("title".into(), json!("Forged title"));
    let failure =
        apply(&mut connection, &tampered, "msg-tampered").expect_err("tampered body is refused");
    match failure {
        StoreTransactionFailure::Operation(AuthenticatedInboundEntityError::Receipt(
            InboxReceiptWriteError::Inbox(message),
        )) => assert_eq!(message, "sync_inbox_identity_digest_mismatch"),
        other => panic!("expected a digest mismatch, got {other:?}"),
    }
    assert_eq!(inbox_state(&connection, "msg-tampered"), "pending");
    assert_eq!(rows(&connection, "SELECT COUNT(*) FROM sync_inbox"), 1);
    assert_eq!(
        rows(&connection, "SELECT COUNT(*) FROM sync_pending_objects"),
        1
    );
}

/// Capacity interaction: accumulated pending receipts block NEW deliveries at
/// the row limit, but the re-delivery of an existing pending receipt never
/// hits the capacity check (the receipt is found before it) and closes,
/// freeing a slot.
#[test]
fn capacity_blocks_new_deliveries_but_redelivery_still_closes() {
    let (_database, mut connection) = database();
    let entity = future_object("capacity-object", HLC);
    apply(&mut connection, &entity, "msg-capacity").expect("parks as pending");

    // Fill the inbox to the row limit with filler pending receipts.
    connection
        .execute_batch(
            "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 100) \
             INSERT INTO sync_inbox(peer_device_id, message_id, payload_sha256, payload_bytes, \
             payload_json, state) \
             SELECT 'filler-peer', 'filler-' || (a.x + 100 * (b.x - 1)), 'x', 0, '', 'pending' \
             FROM cnt a, cnt b WHERE a.x + 100 * (b.x - 1) <= 9999",
        )
        .expect("filler receipts seed");
    let pending_rows = "SELECT COUNT(*) FROM sync_inbox \
         WHERE state IN ('received', 'pending')";
    assert_eq!(rows(&connection, pending_rows), 10000);

    // A new delivery is refused at the limit.
    let newcomer = object_entity("newcomer-object", "Newcomer", HLC);
    let failure = apply(&mut connection, &newcomer, "msg-newcomer")
        .expect_err("capacity refuses new deliveries");
    match failure {
        StoreTransactionFailure::Operation(AuthenticatedInboundEntityError::Receipt(
            InboxReceiptWriteError::Inbox(message),
        )) => assert_eq!(message, "sync_inbox_capacity_exceeded"),
        other => panic!("expected a capacity refusal, got {other:?}"),
    }

    // The type arrives and the replay applies the parked object.
    register_future_type(&connection);

    // The re-delivery of the existing pending receipt bypasses the capacity
    // check (the receipt is found first) and closes, freeing a slot. Closing
    // changes the state, not the row count.
    let closed = apply(&mut connection, &entity, "msg-capacity").expect("redelivery closes");
    assert_eq!(closed.state, InboxState::Applied);
    assert_eq!(rows(&connection, pending_rows), 9999);

    // With a slot free, new deliveries are accepted again.
    let accepted = apply(&mut connection, &newcomer, "msg-newcomer").expect("slot freed");
    assert_eq!(accepted.state, InboxState::Applied);
}

/// The re-delivery really arrives after a reconnect: the sender re-serves
/// every object each session (collect_entities pages without a vector filter),
/// and the receiver's vector never covered the parked object (a Pending
/// outcome is never observed into the vector), so the next session brings the
/// same delivery again and closes the receipt.
#[test]
fn reconnect_brings_the_redelivery_that_closes_the_receipt() {
    let (sender_database, sender) = {
        let database = crate::test_support::TestDatabase::create().expect("sender database");
        let connection = database.open_connection().expect("sender connection");
        (database, connection)
    };
    let _keep_sender = sender_database;
    register_future_type(&sender);
    crate::objects::upsert_object(
        &sender,
        &domain::types::MundusCoreObject {
            id: "served-object".into(),
            type_id: TYPE_ID.into(),
            type_version: TYPE_VERSION.into(),
            title: "Served object".into(),
            content_json: json!({"type": "doc", "content": []}),
            props_json: json!({}),
            created_at: "2026-10-15T00:00:00.000Z".into(),
            updated_at: "2026-10-15T00:00:00.000Z".into(),
            deleted_at: None,
        },
    )
    .expect("sender object seeds");
    sender
        .execute(
            "INSERT INTO object_sync_versions(object_id, hlc, deleted) VALUES (?1, ?2, 0)",
            rusqlite::params!["served-object", HLC],
        )
        .expect("sender revision seeds");

    let (_receiver_database, mut receiver) = database();
    let empty_vector: domain::types::VersionVector = Default::default();

    // Session 1: the sender serves the object; the receiver parks it (its type
    // definition has not arrived yet).
    let served = crate::sync_entities::collect_entities(&sender, &empty_vector, "device-a")
        .expect("sender serves");
    let entity = served
        .iter()
        .find(|entity| entity.id == "served-object")
        .expect("object is served")
        .clone();
    let parked = apply(&mut receiver, &entity, "msg-served").expect("parks as pending");
    assert_eq!(parked.state, InboxState::Pending);

    // The type definition arrives on the receiver; the replay applies the
    // object but cannot reach the receipt.
    register_future_type(&receiver);
    assert_eq!(rows(&receiver, "SELECT COUNT(*) FROM objects"), 1);
    assert_eq!(inbox_state(&receiver, "msg-served"), "pending");

    // Session 2 (reconnect): the receiver's vector still does not cover the
    // object, so the sender serves it again.
    let served_again = crate::sync_entities::collect_entities(&sender, &empty_vector, "device-a")
        .expect("sender re-serves");
    assert!(
        served_again
            .iter()
            .any(|entity| entity.id == "served-object"),
        "the redelivery arrives after the reconnect"
    );

    // The redelivery closes the receipt.
    let closed = apply(&mut receiver, &entity, "msg-served").expect("redelivery closes");
    assert_eq!(closed.state, InboxState::Applied);
    assert_eq!(inbox_state(&receiver, "msg-served"), "applied");
    assert_eq!(rows(&receiver, "SELECT COUNT(*) FROM sync_inbox"), 1);
    assert_eq!(rows(&receiver, "SELECT COUNT(*) FROM objects"), 1);

    // Close the connections before the test databases drop (leak check).
    drop(receiver);
    drop(sender);
}
