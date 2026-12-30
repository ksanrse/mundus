#![allow(clippy::unwrap_used)]

use kernel::sync_transport::PeerSessionTransport;
use std::time::Duration;

use domain::sync_contracts::wire::LanSyncMessage;
use iroh::RelayMode;
use kernel::iroh_transport::{IrohConfig, IrohTransport};
use kernel::sync_bind::SyncBind;
use kernel::sync_transport::{SyncTransport, TransportEvent};
use kernel::types::SyncEntity;
use tokio::sync::mpsc;

type Events = mpsc::UnboundedReceiver<TransportEvent>;

/// The next received frame. The limit only turns a hang into a failure.
async fn next_frame(events: &mut Events) -> LanSyncMessage {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match events.recv().await.expect("transport events") {
                TransportEvent::MessageReceivedFromTransport { msg, .. } => return msg,
                _ => continue,
            }
        }
    })
    .await
    .expect("no frame arrived")
}

/// Sends a data frame and then a registry frame, which always passes, and
/// returns the data ids that arrived ahead of it. The stream is ordered, so
/// an absent id was refused rather than late.
async fn deliver(from: &IrohTransport, to: &mut Events, id: &str) -> Vec<String> {
    from.send(live_change(id)).expect("send data");
    from.send(LanSyncMessage::RegistrySyncStart {
        session_id: id.into(),
    })
    .expect("send marker");
    let mut data = Vec::new();
    loop {
        match next_frame(to).await {
            LanSyncMessage::LiveChange { entity, .. } => data.push(entity.id),
            LanSyncMessage::RegistrySyncStart { session_id } if session_id == id => return data,
            _ => {}
        }
    }
}

fn live_change(id: &str) -> LanSyncMessage {
    LanSyncMessage::LiveChange {
        policy_identity: None,
        change_id: format!("change-{id}"),
        entity: SyncEntity {
            entity_type: "object".to_string(),
            id: id.to_string(),
            data: serde_json::Map::from_iter([("typeId".into(), serde_json::json!("core.note"))]),
            hlc: "2026-10-16T00:00:00.000Z:000001:device-A".to_string(),
            deleted: None,
            origin_device_id: None,
            origin_seq: None,
        },
        origin_device_id: Some("device-A".to_string()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn transport_blocks_data_of_unready_senders_and_unpaired_peers() {
    let (b_events_tx, mut b_events_rx) = mpsc::unbounded_channel();
    let transport_b = IrohTransport::new(IrohConfig {
        device_id: "device-B".into(),
        device_name: "Device B".into(),
        space_id: "admission-test".into(),
        secret_key: None,
        peer_addr: None,
        peer_ticket: None,
        relay_mode: Some(RelayMode::Disabled),
        auth_secret: None,
        bind: SyncBind::Loopback,
        bind_port: None,
    });
    transport_b.start(b_events_tx).await.expect("start B");

    let (a_events_tx, mut a_events_rx) = mpsc::unbounded_channel();
    let transport_a = IrohTransport::new(IrohConfig {
        device_id: "device-A".into(),
        device_name: "Device A".into(),
        space_id: "admission-test".into(),
        secret_key: None,
        peer_addr: transport_b.endpoint_addr(),
        peer_ticket: None,
        relay_mode: Some(RelayMode::Disabled),
        auth_secret: None,
        bind: SyncBind::Loopback,
        bind_port: None,
    });
    transport_a.start(a_events_tx).await.expect("start A");

    for events in [&mut a_events_rx, &mut b_events_rx] {
        while !matches!(next_frame(events).await, LanSyncMessage::Hello { .. }) {}
    }

    let endpoint_a = transport_a.endpoint_id().expect("endpoint A").to_string();
    let endpoint_b = transport_b.endpoint_id().expect("endpoint B").to_string();
    transport_a
        .bind_peer_for_control("device-B", &endpoint_b)
        .expect("bind B on A");
    transport_b
        .bind_peer_for_control("device-A", &endpoint_a)
        .expect("bind A on B");
    transport_b
        .mark_peer_data_ready("device-A", &endpoint_a)
        .expect("admit A on B");

    assert!(
        deliver(&transport_a, &mut b_events_rx, "outbound-pending")
            .await
            .is_empty(),
        "a bound but not admitted sender must not emit user data"
    );

    transport_a
        .mark_peer_data_ready("device-B", &endpoint_b)
        .expect("admit B on A");
    assert_eq!(
        deliver(&transport_a, &mut b_events_rx, "outbound-ready").await,
        ["outbound-ready"],
        "data should flow after the sender is admitted"
    );

    // B no longer trusts the pairing: A is only an endpoint that said Hello.
    transport_b.unbind_peer("device-A").unwrap();
    assert!(
        deliver(&transport_a, &mut b_events_rx, "inbound-unpaired")
            .await
            .is_empty(),
        "an unpaired sender's data must not reach SyncSession"
    );

    // A is paired again but its registry proof has not been handled by B's
    // session yet. That is where B stands when A's first data frame follows the
    // proof: the reader has to queue it for the session, which admits or refuses
    // frames in order.
    transport_b
        .bind_peer_for_control("device-A", &endpoint_a)
        .expect("rebind A on B");
    assert_eq!(
        deliver(&transport_a, &mut b_events_rx, "inbound-early").await,
        ["inbound-early"],
        "a paired peer's early frame must not be dropped"
    );

    transport_a.stop().await;
    transport_b.stop().await;
}

#[test]
fn iroh_transport_validates_transport_key_format() {
    let transport = IrohTransport::new(IrohConfig {
        device_id: "device-A".into(),
        device_name: "Device A".into(),
        space_id: "admission-test".into(),
        secret_key: None,
        peer_addr: None,
        peer_ticket: None,
        relay_mode: Some(RelayMode::Disabled),
        auth_secret: None,
        bind: SyncBind::Loopback,
        bind_port: None,
    });

    assert!(transport
        .bind_peer_for_control("device-B", "not-an-endpoint-id")
        .is_err());
    assert!(transport
        .mark_peer_data_ready("device-B", "not-an-endpoint-id")
        .is_err());
    assert!(transport
        .disconnect_transport_peer("not-an-endpoint-id")
        .is_err());
}
