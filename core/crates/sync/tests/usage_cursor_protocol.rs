#![allow(clippy::unwrap_used)]

use domain::types::{TrackedApp, UsageSession, VersionVector};
use rusqlite::Connection;
use serde_json::json;
use store::open::init_schema;
use store::usage_sync_log::{compact_usage_sync_log, usage_log_complete_through};

fn setup_db() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    init_schema(&connection).unwrap();
    connection
}

fn make_tracked_app(id: &str) -> TrackedApp {
    TrackedApp {
        id: id.to_string(),
        platform: "windows".to_string(),
        exe_path: r"C:\\Apps\\Demo\\demo.exe".to_string(),
        normalized_exe_path: r"c:\\apps\\demo\\demo.exe".to_string(),
        process_name: "demo.exe".to_string(),
        display_name: Some("Demo App".to_string()),
        publisher: Some("Demo Corp".to_string()),
        icon_ref: None,
        first_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
        last_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
    }
}

fn make_usage_session(id: &str, tracked_app_id: &str) -> UsageSession {
    UsageSession {
        id: id.to_string(),
        tracked_app_id: tracked_app_id.to_string(),
        device_id: "device-1".to_string(),
        device_name: "Test Device".to_string(),
        platform: "windows".to_string(),
        started_at: "2026-01-01T00:00:00.000Z".to_string(),
        ended_at: Some("2026-01-01T00:10:00.000Z".to_string()),
        runtime_ms: 600_000,
        foreground_ms: 600_000,
        idle_ms: 0,
        window_title: Some("Demo Window".to_string()),
        process_name: "demo.exe".to_string(),
        exe_path: r"C:\\Apps\\Demo\\demo.exe".to_string(),
        pid_start: Some(1234),
        pid_end: Some(1234),
        meta_json: json!({"note": "session"}),
    }
}

fn stored_vector(connection: &Connection) -> VersionVector {
    store::sync_kv::get_sync_kv(connection, store::VERSION_VECTOR_KEY)
        .unwrap_or(None)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_stored_vector(connection: &Connection, vector: &VersionVector) {
    store::sync_kv::set_sync_kv(
        connection,
        store::VERSION_VECTOR_KEY,
        &serde_json::to_string(vector).unwrap(),
    )
    .unwrap();
}

fn usage_cursor(connection: &Connection, device_id: &str) -> u64 {
    stored_vector(connection)
        .get(&format!("@usage:{device_id}"))
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0)
}

fn count_usage_entities(connection: &Connection) -> i64 {
    connection
        .query_row(
            "SELECT (SELECT COUNT(*) FROM usage_sessions) +
                    (SELECT COUNT(*) FROM usage_events) +
                    (SELECT COUNT(*) FROM usage_days)",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn sync_entity_page(
    connection: &Connection,
    vector: &VersionVector,
    device_id: &str,
    offset: usize,
    limit: usize,
) -> Vec<domain::types::SyncEntity> {
    store::sync_entities::collect_entities_page(connection, vector, device_id, offset, limit)
        .unwrap()
}

fn apply_entity(connection: &Connection, entity: &domain::types::SyncEntity) {
    let transaction = connection.unchecked_transaction().unwrap();
    store::sync_entities::apply_inbound_entity(&transaction, entity).unwrap();
    transaction.commit().unwrap();
}

/// Simulates one VersionVector pull: the server pages Store entities against
/// the peer's vector, the receiver applies them, and the final complete-through
/// claim advances usage cursors. `claims = false` models an older protocol peer.
fn pull_usage(
    server: &Connection,
    server_device: &str,
    client: &Connection,
    claims: bool,
) -> usize {
    let through = claims.then(|| usage_log_complete_through(server, None).unwrap());
    let remote = stored_vector(client);
    let mut offset = 0;
    let mut applied = 0;
    loop {
        let entities = sync_entity_page(server, &remote, server_device, offset, 3);
        if entities.is_empty() {
            break;
        }
        offset += entities.len();
        for entity in entities {
            let is_usage = domain::types::is_sequenced_usage_entity(&entity.entity_type);
            apply_entity(client, &entity);
            applied += usize::from(is_usage);
        }
    }
    if let Some(through) = through {
        let mut vector = stored_vector(client);
        sync::protocol::apply_usage_complete_through(&mut vector, &through);
        save_stored_vector(client, &vector);
    }
    applied
}

fn compacted_usage_server() -> Connection {
    let connection = setup_db();
    store::usage::upsert_tracked_app(&connection, &make_tracked_app("app-1")).unwrap();
    for id in ["s-1", "s-2", "s-3"] {
        store::usage::upsert_usage_session(&connection, &make_usage_session(id, "app-1")).unwrap();
    }
    // Do not backfill fresh HLC refs before inserting the churn fixture.
    let hlc = |seq: u64| format!("2026-08-01T00:00:{seq:02}.000Z:{seq:06}:dev-a");
    for (seq, id) in [
        (1, "s-1"),
        (2, "s-1"),
        (3, "s-2"),
        (4, "s-1"),
        (5, "s-2"),
        (6, "s-3"),
    ] {
        store::usage_sync_log::record_usage_sequence(
            &connection,
            "usage_session",
            id,
            "dev-a",
            seq,
            &hlc(seq),
            false,
        )
        .unwrap();
    }
    assert_eq!(
        compact_usage_sync_log(
            &connection,
            Some("dev-a"),
            "2026-09-01T00:00:00.000Z",
            1_000
        )
        .unwrap(),
        3,
        "fixture must compact refs 1, 2 and 3"
    );
    connection
}

#[test]
fn fresh_device_converges_past_compacted_holes() {
    let server = compacted_usage_server();
    let client = setup_db();
    store::usage::upsert_tracked_app(&client, &make_tracked_app("app-1")).unwrap();

    assert_eq!(pull_usage(&server, "dev-a", &client, true), 3);
    assert_eq!(count_usage_entities(&client), 3);
    assert_eq!(usage_cursor(&client, "dev-a"), 6);
    assert_eq!(pull_usage(&server, "dev-a", &client, true), 0);
}

#[test]
fn complete_through_does_not_jump_mid_page() {
    let server = compacted_usage_server();
    let client = setup_db();
    store::usage::upsert_tracked_app(&client, &make_tracked_app("app-1")).unwrap();

    let remote = stored_vector(&client);
    let first_page = sync_entity_page(&server, &remote, "dev-a", 0, 2);
    assert_eq!(first_page.len(), 2);
    for entity in &first_page {
        apply_entity(&client, entity);
    }
    assert_eq!(
        usage_cursor(&client, "dev-a"),
        0,
        "cursor must not jump: seqs 1..3 are compacted holes on the receiver"
    );

    let through = usage_log_complete_through(&server, None).unwrap();
    let mut vector = stored_vector(&client);
    sync::protocol::apply_usage_complete_through(&mut vector, &through);
    save_stored_vector(&client, &vector);
    assert_eq!(usage_cursor(&client, "dev-a"), 6);
}

#[test]
fn relay_converges_with_compaction_on_both_hops() {
    let server_a = compacted_usage_server();
    let relay_b = setup_db();
    store::usage::upsert_tracked_app(&relay_b, &make_tracked_app("app-1")).unwrap();
    pull_usage(&server_a, "dev-a", &relay_b, true);
    assert_eq!(usage_cursor(&relay_b, "dev-a"), 6);

    store::usage::upsert_usage_session(&relay_b, &make_usage_session("s-b1", "app-1")).unwrap();
    for (seq, hlc) in [
        (1, "2026-08-01T00:00:01.000Z:000001:dev-b"),
        (2, "2026-08-01T00:00:02.000Z:000002:dev-b"),
    ] {
        store::usage_sync_log::record_usage_sequence(
            &relay_b,
            "usage_session",
            "s-b1",
            "dev-b",
            seq,
            hlc,
            false,
        )
        .unwrap();
    }
    assert_eq!(
        compact_usage_sync_log(&relay_b, Some("dev-b"), "2026-09-01T00:00:00.000Z", 1_000).unwrap(),
        1
    );

    let client_c = setup_db();
    store::usage::upsert_tracked_app(&client_c, &make_tracked_app("app-1")).unwrap();
    pull_usage(&relay_b, "dev-b", &client_c, true);
    assert_eq!(count_usage_entities(&client_c), 4);
    assert_eq!(usage_cursor(&client_c, "dev-a"), 6);
    assert_eq!(usage_cursor(&client_c, "dev-b"), 2);
    assert_eq!(pull_usage(&relay_b, "dev-b", &client_c, true), 0);
}

#[test]
fn old_protocol_peer_still_converges_without_claims() {
    let server = compacted_usage_server();
    let client = setup_db();
    store::usage::upsert_tracked_app(&client, &make_tracked_app("app-1")).unwrap();

    assert_eq!(pull_usage(&server, "dev-a", &client, false), 3);
    assert_eq!(count_usage_entities(&client), 3);
    assert_eq!(
        usage_cursor(&client, "dev-a"),
        0,
        "contiguous cursor stops at the first hole — pre-fix behaviour"
    );
    assert_eq!(pull_usage(&server, "dev-a", &client, false), 3);
}

#[test]
fn complete_through_snapshot_excludes_mid_stream_appends() {
    let server = compacted_usage_server();
    let client = setup_db();
    store::usage::upsert_tracked_app(&client, &make_tracked_app("app-1")).unwrap();

    let through = usage_log_complete_through(&server, None).unwrap();
    assert_eq!(through["dev-a"], 6);

    let remote = stored_vector(&client);
    let mut offset = 0;
    let mut appended = false;
    loop {
        let entities = sync_entity_page(&server, &remote, "dev-a", offset, 3);
        if entities.is_empty() {
            break;
        }
        offset += entities.len();
        for entity in entities {
            apply_entity(&client, &entity);
        }
        if !appended {
            appended = true;
            store::usage::upsert_usage_session(&server, &make_usage_session("s-4", "app-1"))
                .unwrap();
            store::usage_sync_log::record_usage_sequence(
                &server,
                "usage_session",
                "s-4",
                "dev-a",
                7,
                "2026-10-01T00:00:07.000Z:000007:dev-a",
                false,
            )
            .unwrap();
        }
    }

    let mut vector = stored_vector(&client);
    sync::protocol::apply_usage_complete_through(&mut vector, &through);
    save_stored_vector(&client, &vector);
    assert_eq!(usage_cursor(&client, "dev-a"), 6);
    assert!(pull_usage(&server, "dev-a", &client, true) >= 1);
    assert_eq!(usage_cursor(&client, "dev-a"), 7);
}

/// What the serve path hands a peer per sequenced usage entity: current state,
/// version hlc and tombstone flag. Ref compaction may not move any of it.
fn served_usage_state(connection: &Connection) -> Vec<(String, String, String, serde_json::Value)> {
    let mut served: Vec<_> =
        store::sync_entities::collect_entities(connection, &VersionVector::new(), "device")
            .unwrap()
            .into_iter()
            .filter(|entity| domain::types::is_sequenced_usage_entity(&entity.entity_type))
            .map(|entity| {
                (
                    entity.entity_type,
                    entity.id,
                    entity.hlc,
                    serde_json::to_value(&entity.data).unwrap(),
                )
            })
            .collect();
    served.sort_by(|left, right| (&left.0, &left.1).cmp(&(&right.0, &right.1)));
    served.dedup();
    served
}

/// The per-entity version hlc the serve path resolves state through; the write
/// path stamps it in `usage_sync_versions`.
fn stamp_version(connection: &Connection, id: &str, hlc: &str) {
    connection
        .execute(
            "INSERT INTO usage_sync_versions(entity_type, entity_id, hlc)
             VALUES ('usage_session', ?1, ?2)
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET hlc = excluded.hlc",
            rusqlite::params![id, hlc],
        )
        .unwrap();
}

#[test]
fn peer_offline_past_the_horizon_converges_to_the_same_state() {
    let server = setup_db();
    store::usage::upsert_tracked_app(&server, &make_tracked_app("app-1")).unwrap();
    for id in ["s-1", "s-2"] {
        store::usage::upsert_usage_session(&server, &make_usage_session(id, "app-1")).unwrap();
    }
    for (seq, id) in [(1, "s-1"), (2, "s-2")] {
        let hlc = format!("2026-08-01T00:00:0{seq}.000Z:{seq:06}:dev-a");
        store::usage_sync_log::record_usage_sequence(
            &server,
            "usage_session",
            id,
            "dev-a",
            seq,
            &hlc,
            false,
        )
        .unwrap();
        stamp_version(&server, id, &hlc);
    }

    let client = setup_db();
    store::usage::upsert_tracked_app(&client, &make_tracked_app("app-1")).unwrap();
    assert_eq!(pull_usage(&server, "dev-a", &client, true), 2);
    assert_eq!(usage_cursor(&client, "dev-a"), 2);
    let stale = served_usage_state(&client);

    // Six weeks of churn while the peer is off, then the pass the Engine runs:
    // every superseded ref older than the horizon goes, so the whole window the
    // peer would have walked incrementally is gone and only the newest ref per
    // entity is left to carry the state.
    for step in 3_u64..=40 {
        let id = if step % 2 == 0 { "s-1" } else { "s-2" };
        let offset = step - 3; // days after the peer's last sync
        let day = if offset < 30 {
            format!("2026-08-{:02}", offset + 2)
        } else {
            format!("2026-09-{:02}", offset - 29)
        };
        let hlc = format!("{day}T00:00:00.000Z:{step:06}:dev-a");
        let mut session = make_usage_session(id, "app-1");
        session.runtime_ms = 600_000 + step as i64 * 1_000;
        store::usage::upsert_usage_session(&server, &session).unwrap();
        store::usage_sync_log::record_usage_sequence(
            &server,
            "usage_session",
            id,
            "dev-a",
            step,
            &hlc,
            false,
        )
        .unwrap();
        stamp_version(&server, id, &hlc);
    }
    assert_eq!(
        compact_usage_sync_log(&server, Some("dev-a"), "2026-09-09T00:00:00.000Z", 1_000).unwrap(),
        38,
        "the peer's whole incremental window is compacted away"
    );

    assert_eq!(pull_usage(&server, "dev-a", &client, true), 2);
    let fresh = served_usage_state(&client);
    assert_ne!(stale, fresh, "the peer must pick up the newer state");
    assert_eq!(
        fresh,
        served_usage_state(&server),
        "state, hlc and entity set converge with the source"
    );
    assert_eq!(usage_cursor(&client, "dev-a"), 40);
    assert_eq!(pull_usage(&server, "dev-a", &client, true), 0);
}
