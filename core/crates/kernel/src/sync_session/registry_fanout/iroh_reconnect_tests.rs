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

/// Three nodes: A (Mac) and C (PC) only know B's (Server) ticket. Once both
/// connect to B, signed mesh peer-ticket gossip teaches A and C each other's
/// tickets; they connect directly and keep syncing even after B shuts down.
#[tokio::test]
async fn mesh_peer_tickets_connect_peers_directly_and_survive_hub_shutdown() {
    let db_a = ::store::test_support::TestDatabase::create().unwrap();
    let db_b = ::store::test_support::TestDatabase::create().unwrap();
    let db_c = ::store::test_support::TestDatabase::create().unwrap();
    let a = open_peer(db_a.path(), "mac-a").await;
    let b = open_peer(db_b.path(), "server-b").await;
    let c = open_peer(db_c.path(), "pc-c").await;

    let ep_a = a.secret.public().to_string();
    let ep_b = b.secret.public().to_string();
    let ep_c = c.secret.public().to_string();

    // Only hub-and-spoke pairings exist initially: A <-> B and C <-> B.
    // Neither A nor C has ever been paired directly with the other.
    a.storage
        .enroll_paired_device("mac-a", "server-b", &ep_b)
        .await
        .unwrap();
    b.storage
        .enroll_paired_device("server-b", "mac-a", &ep_a)
        .await
        .unwrap();
    c.storage
        .enroll_paired_device("pc-c", "server-b", &ep_b)
        .await
        .unwrap();
    b.storage
        .enroll_paired_device("server-b", "pc-c", &ep_c)
        .await
        .unwrap();

    // Start B (server), then A and C dialing only B.
    let (session_b, transport_b) = start(&b, "server-b", None).await;
    let addr_b = transport_b.endpoint_addr().expect("server-b addr");
    let ticket_b = transport_b.our_ticket().await.expect("server-b ticket");
    session_b.set_local_ticket(ticket_b).await;

    let (session_a, transport_a) = start(&a, "mac-a", Some(addr_b.clone())).await;
    let ticket_a = transport_a.our_ticket().await.expect("mac-a ticket");
    session_a.set_local_ticket(ticket_a).await;

    let (session_c, transport_c) = start(&c, "pc-c", Some(addr_b)).await;
    let ticket_c = transport_c.our_ticket().await.expect("pc-c ticket");
    session_c.set_local_ticket(ticket_c).await;

    // Both A and C must connect directly to each other via gossiped tickets.
    until("A becomes data-ready with C directly", || {
        transport_a.registry().is_data_ready_endpoint(&ep_c)
    })
    .await;
    until("C becomes data-ready with A directly", || {
        transport_c.registry().is_data_ready_endpoint(&ep_a)
    })
    .await;

    // Shut down Server B completely — A and C must remain connected directly.
    session_b.stop().await;

    until("A sees B disconnected", || {
        !transport_a.registry().is_data_ready_endpoint(&ep_b)
    })
    .await;
    until("C sees B disconnected", || {
        !transport_c.registry().is_data_ready_endpoint(&ep_b)
    })
    .await;

    assert!(
        transport_a.registry().is_data_ready_endpoint(&ep_c),
        "A must stay directly connected to C after B shuts down"
    );
    assert!(
        transport_c.registry().is_data_ready_endpoint(&ep_a),
        "C must stay directly connected to A after B shuts down"
    );

    // Persisted peer tickets must include the mesh-learned peer so reboot works too.
    let c_persisted = session_c.load_persisted_peer_tickets().await;
    assert!(
        c_persisted.len() >= 2,
        "C should have persisted both B's and A's tickets, got {}",
        c_persisted.len()
    );

    session_a.stop().await;
    session_c.stop().await;
    for mut peer in [a, b, c] {
        peer.owner
            .shutdown(Instant::now() + Duration::from_secs(5))
            .await
            .expect("database actor shutdown");
    }
}

/// A ticket the user paired with, remembered locally (an accepted pairing
/// code or the legacy boot ticket), is dialed again after a restart even when
/// the peer never gossips a signed mesh ticket (a pre-mesh peer).
#[tokio::test(flavor = "multi_thread")]
async fn trusted_dial_ticket_reconnects_without_signed_tickets() {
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
    let ticket_a = transport_a.our_ticket().await.expect("device-A ticket");

    // The first session remembers the ticket the way an accepted pairing
    // does; neither side publishes a signed mesh ticket here.
    let (session_b1, _) = start(&b, "device-B", None).await;
    session_b1.remember_peer_dial_ticket(&ticket_a).await;
    session_b1.stop().await;

    let (session_b2, transport_b2) = start(&b, "device-B", None).await;
    assert!(
        session_b2.load_persisted_peer_tickets().await.is_empty(),
        "no peer-signed tickets exist in this scenario"
    );
    session_b2.start_persisted_peer_dialers().await;

    until("B dials A from its trusted dial ticket", || {
        transport_a.registry().is_data_ready_endpoint(&endpoint_b)
            && transport_b2.registry().is_data_ready_endpoint(&endpoint_a)
    })
    .await;

    // Disconnecting the peer drops the trusted ticket and stops its dialer.
    session_b2
        .disconnect_peer("device-A")
        .await
        .expect("disconnect peer");
    assert!(
        b.storage.load_peer_dial_tickets().await.unwrap().is_empty(),
        "disconnect must drop the trusted dial ticket"
    );

    session_a.stop().await;
    session_b2.stop().await;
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
