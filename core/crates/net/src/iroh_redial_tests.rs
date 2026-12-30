use std::time::Duration;

use domain::sync_contracts::transport::{PeerSessionTransport, SyncTransport, TransportEvent};
use domain::sync_contracts::wire::LanSyncMessage;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{from_ticket, IrohConfig, IrohTransport, RelayMode};
use crate::sync_bind::SyncBind;

fn node(name: &str, peer_ticket: Option<String>) -> IrohTransport {
    IrohTransport::new(IrohConfig {
        device_id: name.into(),
        device_name: name.into(),
        space_id: "redial".into(),
        secret_key: None,
        peer_addr: None,
        peer_ticket,
        relay_mode: Some(RelayMode::Disabled),
        auth_secret: None,
        bind: SyncBind::Loopback,
        bind_port: None,
    })
}

async fn next_hello(events: &mut mpsc::UnboundedReceiver<TransportEvent>) -> Instant {
    // The limit only ends a test that hangs.
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match events.recv().await.expect("transport events") {
                TransportEvent::MessageReceived {
                    msg: LanSyncMessage::Hello { .. },
                    ..
                }
                | TransportEvent::MessageReceivedFromTransport {
                    msg: LanSyncMessage::Hello { .. },
                    ..
                } => return Instant::now(),
                _ => {}
            }
        }
    })
    .await
    .expect("the dialer must come back")
}

/// A peer that is turned away before it ever becomes data-ready must not be
/// back every second for as long as the refusal lasts.
#[tokio::test(flavor = "multi_thread")]
async fn a_peer_refused_again_and_again_waits_longer_each_time() {
    let (events, mut refused) = mpsc::unbounded_channel();
    let listener = node("listener", None);
    listener.start(events).await.expect("listener starts");
    let (events, _dialer_events) = mpsc::unbounded_channel();
    let dialer = node("dialer", listener.our_ticket().await.ok());
    dialer.start(events).await.expect("dialer starts");
    let ticket = dialer.our_ticket().await.expect("dialer ticket");
    let dialer_key = from_ticket(&ticket).expect("own ticket").id.to_string();

    let mut arrivals = Vec::new();
    while arrivals.len() < 4 {
        arrivals.push(next_hello(&mut refused).await);
        listener.drop_transport_peer(&dialer_key).expect("refusal");
    }

    // The pauses are 1 s, 2 s, 4 s; a pause is never cut short, so only a
    // pause that did not grow can fail this.
    let last = arrivals[3] - arrivals[2];
    assert!(last >= Duration::from_secs(3), "redialed after {last:?}");
    dialer.stop().await;
    listener.stop().await;
}
