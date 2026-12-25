use std::time::Instant;

use tokio::sync::oneshot;

use super::*;

fn pending_map_with(request_id: &str, target: &str, now: Instant) -> MgmtPendingMap {
    let mut map = MgmtPendingMap::default();
    let (reply, _rx) = oneshot::channel();
    map.insert(request_id.to_string(), target.to_string(), reply, now);
    map
}

#[test]
fn allowlist_rejects_unknown_operations() {
    assert!(mgmt_operation_allowed("status"));
    assert!(!mgmt_operation_allowed("reboot"));
    assert!(!mgmt_operation_allowed(""));
    assert!(!mgmt_operation_allowed("status "));
    // The hold fault injection stays closed without the test gate.
    assert!(!mgmt_operation_allowed(MGMT_HOLD_OPERATION));
}

#[test]
fn pending_map_expires_entries_past_the_deadline() {
    let now = Instant::now();
    let mut map = pending_map_with("req-1", "device-b", now);
    assert_eq!(map.len(), 1);

    // Before the deadline the entry survives a purge.
    map.purge_expired(now + MGMT_DEADLINE - Duration::from_millis(1));
    assert_eq!(map.len(), 1);

    // At the deadline it is dropped; the waiter sees the cancellation.
    map.purge_expired(now + MGMT_DEADLINE);
    assert_eq!(map.len(), 0);
}

#[test]
fn pending_map_insert_purges_expired_entries() {
    let now = Instant::now();
    let mut map = pending_map_with("req-old", "device-b", now);
    let (reply, _rx) = oneshot::channel();
    map.insert(
        "req-new".to_string(),
        "device-c".to_string(),
        reply,
        now + MGMT_DEADLINE,
    );
    assert_eq!(map.len(), 1);
    assert!(map.remove("req-old").is_none());
    assert!(map.remove("req-new").is_some());
}

#[test]
fn disconnect_fails_only_the_pending_requests_for_that_target() {
    let now = Instant::now();
    let mut map = MgmtPendingMap::default();
    let (reply_b, mut rx_b) = oneshot::channel();
    map.insert("req-1".to_string(), "device-b".to_string(), reply_b, now);
    let (reply_c, _rx_c) = oneshot::channel();
    map.insert("req-2".to_string(), "device-c".to_string(), reply_c, now);

    assert_eq!(map.fail_target("device-b"), 1);
    assert_eq!(map.len(), 1);
    // The failed waiter receives an explicit peer_offline result...
    let Ok(result) = rx_b.try_recv() else {
        panic!("the failed pending entry must answer peer_offline");
    };
    assert_eq!(result.error.as_deref(), Some("peer_offline"));
    assert!(!result.ok);
    // ...and the other target's entry is untouched.
    assert!(map.remove("req-2").is_some());
}

#[test]
fn duplicate_request_id_returns_the_cached_response() {
    let now = Instant::now();
    let mut cache = MgmtResponseCache::default();
    let result = MgmtResultWire {
        ok: true,
        status: Some(MgmtStatusWire {
            device_id: "device-b".to_string(),
            device_name: "B".to_string(),
            running: true,
            peers: vec![],
        }),
        error: None,
    };
    assert!(cache.get("device-a", "req-1", now).is_none());
    cache.insert("device-a", "req-1", result.clone(), now);

    // The same (origin, request_id) is answered from the cache...
    assert_eq!(cache.get("device-a", "req-1", now), Some(result.clone()));
    // ...but a different origin or request id is not.
    assert!(cache.get("device-c", "req-1", now).is_none());
    assert!(cache.get("device-a", "req-2", now).is_none());
}

#[test]
fn response_cache_entries_expire() {
    let now = Instant::now();
    let mut cache = MgmtResponseCache::default();
    let result = MgmtResultWire {
        ok: false,
        status: None,
        error: Some("unauthorized".to_string()),
    };
    cache.insert("device-a", "req-1", result, now);
    assert_eq!(cache.len(), 1);
    assert!(cache
        .get("device-a", "req-1", now + MGMT_CACHE_TTL)
        .is_none());
    assert_eq!(cache.len(), 0);
}

#[test]
fn outcome_maps_wire_results_to_stable_error_codes() {
    let ok = MgmtOutcome::from_result(
        "req-1".to_string(),
        "device-b",
        MgmtResultWire {
            ok: true,
            status: Some(MgmtStatusWire {
                device_id: "device-b".to_string(),
                device_name: "B".to_string(),
                running: true,
                peers: vec![],
            }),
            error: None,
        },
    );
    let MgmtOutcome::Ok { status, .. } = ok else {
        panic!("an ok result must map to MgmtOutcome::Ok");
    };
    assert_eq!(status.device_id, "device-b");

    // A peer cannot inject arbitrary error codes into the control envelope.
    let bogus = MgmtOutcome::from_result(
        "req-2".to_string(),
        "device-b",
        MgmtResultWire {
            ok: false,
            status: None,
            error: Some("rm -rf /".to_string()),
        },
    );
    assert!(matches!(
        bogus,
        MgmtOutcome::Err {
            code: "target_error",
            ..
        }
    ));

    let known = MgmtOutcome::from_result(
        "req-3".to_string(),
        "device-b",
        MgmtResultWire {
            ok: false,
            status: None,
            error: Some("unauthorized".to_string()),
        },
    );
    assert!(matches!(
        known,
        MgmtOutcome::Err {
            code: "unauthorized",
            ..
        }
    ));
}
