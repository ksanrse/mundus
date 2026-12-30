use super::super::*;
use super::sqlite_test_support::{open_peer, ActorPeer};
use crate::iroh_transport::{IrohConfig, IrohTransport};
use crate::replication_storage::{PeerIdentityBackend, SyncRuntimeStorage};
use crate::sync_bind::SyncBind;
use ::net::iroh::{EndpointAddr, RelayMode};
use std::sync::Arc;
use std::time::{Duration, Instant};

async fn start(
    peer: &ActorPeer,
    device_id: &str,
    peer_addr: Option<EndpointAddr>,
) -> (Arc<SyncSession>, Arc<IrohTransport>) {
    let transport = Arc::new(IrohTransport::new(IrohConfig {
        device_id: device_id.into(),
        device_name: device_id.into(),
        space_id: "reconnect".into(),
        secret_key: Some(peer.secret.clone()),
        peer_addr,
        peer_ticket: None,
        relay_mode: Some(RelayMode::Disabled),
        auth_secret: None,
        bind: SyncBind::Loopback,
        bind_port: None,
    }));
    let session = SyncSession::with_peer_transport(
        peer.storage.clone() as Arc<dyn SyncRuntimeStorage>,
        SyncSessionConfig {
            relay_url: String::new(),
            relay_api_key: None,
            space_id: "reconnect".into(),
            device_id: device_id.into(),
            device_name: device_id.into(),
            auth_secret: None,
        },
        transport.clone(),
    )
    .expect("SyncSession");
    session.start().await.unwrap();
    (session, transport)
}

/// Waits for a state the transport only exposes as a value; the limit turns a
/// hang into a failure.
async fn until(what: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out: {what}"));
}

/// Windows cannot delete a test database while its actor still has it open.
async fn close(a: ActorPeer, b: ActorPeer) {
    for mut peer in [a, b] {
        peer.owner
            .shutdown(Instant::now() + Duration::from_secs(5))
            .await
            .expect("database actor shutdown");
    }
}

/// A peer that comes back before this side saw its old connection die replaces
/// that connection. The registry exchange has to start over, or the returning
/// peer never becomes data-ready.
async fn peer_returns_over_a_replaced_connection(listener: &str, dialer: &str) {
    let database_a = ::store::test_support::TestDatabase::create().unwrap();
    let database_b = ::store::test_support::TestDatabase::create().unwrap();
    let a = open_peer(database_a.path(), listener).await;
    let b = open_peer(database_b.path(), dialer).await;
    let endpoint_a = a.secret.public().to_string();
    let endpoint_b = b.secret.public().to_string();
    a.storage
        .enroll_paired_device(listener, dialer, &endpoint_b)
        .await
        .unwrap();
    b.storage
        .enroll_paired_device(dialer, listener, &endpoint_a)
        .await
        .unwrap();

    let (session_a, transport_a) = start(&a, listener, None).await;
    let address_a = transport_a.endpoint_addr();
    let (old_session, old_transport) = start(&b, dialer, address_a.clone()).await;
    until("first connection is ready", || {
        transport_a.registry().is_data_ready_endpoint(&endpoint_b)
            && old_transport.registry().is_data_ready_endpoint(&endpoint_a)
    })
    .await;

    let (new_session, new_transport) = start(&b, dialer, address_a).await;
    // A's Hello arrived, so A has taken the new connection in place of the old.
    until("the new connection is up", || {
        new_transport.registry().is_bound_endpoint(&endpoint_a)
    })
    .await;
    old_session.stop().await;

    until("both sides are ready again", || {
        transport_a.registry().is_data_ready_endpoint(&endpoint_b)
            && new_transport.registry().is_data_ready_endpoint(&endpoint_a)
    })
    .await;

    new_session.stop().await;
    session_a.stop().await;
    close(a, b).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn replaced_connection_restarts_the_exchange_when_the_listener_has_the_lower_id() {
    peer_returns_over_a_replaced_connection("device-A", "device-B").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn replaced_connection_restarts_the_exchange_when_the_dialer_has_the_lower_id() {
    peer_returns_over_a_replaced_connection("device-B", "device-A").await;
}

/// A side that drops a connection after a failed exchange has to forget the
/// peer too, or it ignores the redial, and the dialer must still redial.
async fn a_dropped_connection_comes_back(listener_drops: bool) {
    let database_a = ::store::test_support::TestDatabase::create().unwrap();
    let database_b = ::store::test_support::TestDatabase::create().unwrap();
    let a = open_peer(database_a.path(), "device-A").await;
    let b = open_peer(database_b.path(), "device-B").await;
    let endpoint_a = a.secret.public().to_string();
    let endpoint_b = b.secret.public().to_string();
    a.storage
        .enroll_paired_device("device-A", "device-B", &endpoint_b)
        .await
        .unwrap();
    b.storage
        .enroll_paired_device("device-B", "device-A", &endpoint_a)
        .await
        .unwrap();

    let (session_a, transport_a) = start(&a, "device-A", None).await;
    let (session_b, transport_b) = start(&b, "device-B", transport_a.endpoint_addr()).await;
    let ready = || {
        transport_a.registry().is_data_ready_endpoint(&endpoint_b)
            && transport_b.registry().is_data_ready_endpoint(&endpoint_a)
    };
    until("first connection is ready", ready).await;

    let (dropping, transport, other) = if listener_drops {
        (&session_a, &transport_a, &endpoint_b)
    } else {
        (&session_b, &transport_b, &endpoint_a)
    };
    dropping.drop_iroh_transport_endpoint(other);
    assert!(!transport.registry().is_data_ready_endpoint(other));
    until("both sides are ready again", ready).await;

    session_b.stop().await;
    session_a.stop().await;
    close(a, b).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_dropped_by_the_listener_restarts_the_exchange() {
    a_dropped_connection_comes_back(true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_dropped_by_the_dialer_is_redialed() {
    a_dropped_connection_comes_back(false).await;
}
