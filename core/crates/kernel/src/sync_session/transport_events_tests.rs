#![allow(clippy::unwrap_used)]

//! Integration test: `SyncSession` peer-state handling for transport lifecycle
//! events.
//!
//! Regression coverage for a dropped transport-level socket (e.g.
//! the relay WebSocket) must evict all authenticated peers, and a per-peer
//! `Disconnected` carrying our own device id must evict nothing.

use ::domain::sync_contracts::protocol_negotiation::ProtocolOffer;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::mpsc;

use crate::db::SqliteStorageBackend;
use crate::replication_storage::PeerIdentityBackend;
use crate::sync_server::SyncRuntimeStorage;
use crate::sync_session::{SyncSession, SyncSessionConfig};
use crate::sync_transport::{PeerSessionTransport, SyncTransport, TransportEvent};
use ::domain::sync_contracts::peer_control::{PeerControlSendOutcome, PeerSessionControl};
use ::domain::sync_contracts::wire::{LanSyncMessage, PROTOCOL_VERSION};

struct StubTransport {
    event_tx: StdMutex<Option<mpsc::UnboundedSender<TransportEvent>>>,
}

// These tests start from an already-paired Hello before injecting lifecycle
// events, so the stub supplies the complete peer-session contract.
#[async_trait::async_trait]
impl SyncTransport for StubTransport {
    async fn start(&self, event_tx: mpsc::UnboundedSender<TransportEvent>) -> Result<(), String> {
        *self.event_tx.lock().unwrap() = Some(event_tx);
        Ok(())
    }
    fn send(&self, _msg: LanSyncMessage) -> Result<(), String> {
        Ok(())
    }

    async fn stop(&self) {}
}

#[async_trait::async_trait]
impl PeerSessionTransport for StubTransport {
    async fn send_to(&self, _: &str, _: LanSyncMessage) -> Result<(), String> {
        Ok(())
    }
    fn bind_peer_for_control(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn mark_peer_data_ready(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn unbind_peer(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    async fn send_to_transport_peer(
        &self,
        _: &str,
        _: LanSyncMessage,
    ) -> Result<crate::sync_transport::AddressedSendOutcome, String> {
        Ok(crate::sync_transport::AddressedSendOutcome::Sent)
    }
    fn disconnect_peer(
        &self,
        _: &str,
    ) -> Result<::domain::sync_contracts::transport::PeerDisconnectOutcome, String> {
        Ok(::domain::sync_contracts::transport::PeerDisconnectOutcome::PeerClosed)
    }
    fn disconnect_transport_peer(
        &self,
        _: &str,
    ) -> Result<::domain::sync_contracts::transport::PeerDisconnectOutcome, String> {
        Ok(::domain::sync_contracts::transport::PeerDisconnectOutcome::PeerClosed)
    }
}

#[async_trait::async_trait]
impl PeerSessionControl for StubTransport {
    async fn send_control_to_endpoint(
        &self,
        _: &str,
        _: LanSyncMessage,
    ) -> Result<PeerControlSendOutcome, String> {
        Ok(PeerControlSendOutcome::Sent)
    }
    fn mark_peer_data_ready(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn unbind_peer(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn disconnect_peer(
        &self,
        _: &str,
    ) -> Result<::domain::sync_contracts::transport::PeerDisconnectOutcome, String> {
        Ok(::domain::sync_contracts::transport::PeerDisconnectOutcome::PeerClosed)
    }
    fn disconnect_transport_endpoint(
        &self,
        _: &str,
    ) -> Result<::domain::sync_contracts::transport::PeerDisconnectOutcome, String> {
        Ok(::domain::sync_contracts::transport::PeerDisconnectOutcome::PeerClosed)
    }
}

async fn relay_with_stub() -> (
    Arc<SyncSession>,
    Arc<SqliteStorageBackend>,
    mpsc::UnboundedSender<TransportEvent>,
    String,
    ::store::test_support::TestDatabase,
) {
    let database = ::store::test_support::TestDatabase::create().unwrap();
    let backend = Arc::new(
        SqliteStorageBackend::open_for_test(database.path().to_str().unwrap().to_owned())
            .await
            .unwrap(),
    );
    backend.set_device_id("me").unwrap();
    let peer_endpoint = iroh::SecretKey::generate().public().to_string();
    backend
        .enroll_paired_device("me", "peer-x", &peer_endpoint)
        .await
        .unwrap();

    let transport = Arc::new(StubTransport {
        event_tx: StdMutex::new(None),
    });
    let relay = SyncSession::with_peer_transport(
        backend.clone() as Arc<dyn SyncRuntimeStorage>,
        SyncSessionConfig {
            relay_url: String::new(),
            relay_api_key: None,
            space_id: "s".to_string(),
            device_id: "me".to_string(),
            device_name: "Me".to_string(),
            auth_secret: None,
        },
        transport.clone(),
    )
    .unwrap();
    relay.start().await.unwrap();

    let tx = transport
        .event_tx
        .lock()
        .unwrap()
        .clone()
        .expect("event_tx installed");
    (relay, backend, tx, peer_endpoint, database)
}

/// Generous hang guard for event waits — the peer list state is the real
/// condition; the cap only bounds a wedged relay under load.
const EVENT_GUARD: Duration = Duration::from_secs(60);

async fn wait_for_peer(relay: &SyncSession) {
    tokio::time::timeout(EVENT_GUARD, async {
        while relay.get_connected_peer_entries().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("peer never registered");
}

async fn wait_for_no_peers(relay: &SyncSession) {
    tokio::time::timeout(EVENT_GUARD, async {
        while !relay.get_connected_peer_entries().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("peers never evicted");
}

fn send_hello(tx: &mpsc::UnboundedSender<TransportEvent>, peer_endpoint: &str) {
    let offer = ProtocolOffer::current_with_registry_history(true);
    tx.send(TransportEvent::MessageReceivedFromTransport {
        from_device_id: "peer-x".to_string(),
        transport_public_key: peer_endpoint.to_owned(),
        msg: LanSyncMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_id: "peer-x".to_string(),
            device_name: "Peer X".to_string(),
            space_id: "s".to_string(),
            addresses: None,
            auth_nonce: None,
            auth_hmac: None,
            platform: None,
            app_version: None,
            supported_protocol_versions: Some(offer.version_ids()),
            supported_capabilities: Some(offer.capability_ids()),
            negotiated_capabilities: None,
            negotiation_hmac: None,
        },
    })
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_dropped_evicts_all_peers() {
    let (relay, backend, tx, peer_endpoint, database) = relay_with_stub().await;
    send_hello(&tx, &peer_endpoint);
    wait_for_peer(&relay).await;
    assert_eq!(
        relay.get_connected_peer_entries().await,
        vec![crate::sync_server::PeerEntry {
            device_id: "peer-x".to_string(),
            device_name: "Peer X".to_string(),
            platform: None,
            app_version: None,
        }]
    );

    // RelayTransport emits TransportDropped when the multiplexed relay
    // socket drops (see relay_transport.rs reconnect loop). Before
    // it emitted Disconnected{our own id}, which evicted nothing and left
    // stale authenticated peers — reconnects never re-fired on_peer_connect.
    tx.send(TransportEvent::TransportDropped).unwrap();
    // Wait on the eviction itself — a fixed sleep both flakes under load and
    // can pass before the event is even processed.
    wait_for_no_peers(&relay).await;
    relay.stop().await;
    drop(relay);
    backend
        .shutdown_for_test(std::time::Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    drop(database);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_with_own_device_id_is_ignored() {
    let (relay, backend, tx, peer_endpoint, database) = relay_with_stub().await;
    send_hello(&tx, &peer_endpoint);
    wait_for_peer(&relay).await;

    // A Disconnected carrying our own device id (unresolvable remote, e.g.
    // iroh registry miss) must not evict the real peer.
    tx.send(TransportEvent::Disconnected {
        device_id: "me".to_string(),
    })
    .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        relay.get_connected_peer_entries().await,
        vec![crate::sync_server::PeerEntry {
            device_id: "peer-x".to_string(),
            device_name: "Peer X".to_string(),
            platform: None,
            app_version: None,
        }]
    );
    relay.stop().await;
    drop(relay);
    backend
        .shutdown_for_test(std::time::Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    drop(database);
}

/// The iroh reader hands a paired peer's data frames over before the registry
/// exchange is done, so the session is what has to refuse them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn data_from_a_peer_without_registry_admission_is_not_applied() {
    let (relay, backend, tx, peer_endpoint, database) = relay_with_stub().await;
    send_hello(&tx, &peer_endpoint);
    wait_for_peer(&relay).await;
    let applied = Arc::new(StdMutex::new(Vec::new()));
    let seen = Arc::clone(&applied);
    relay
        .set_on_change(Arc::new(move |entity| seen.lock().unwrap().push(entity.id)))
        .await;

    tx.send(TransportEvent::MessageReceivedFromTransport {
        from_device_id: "peer-x".to_string(),
        transport_public_key: peer_endpoint,
        msg: LanSyncMessage::LiveChange {
            policy_identity: None,
            change_id: "early".to_string(),
            entity: crate::types::SyncEntity {
                entity_type: "object".to_string(),
                id: "note-from-peer".to_string(),
                data: serde_json::Map::from_iter([
                    ("typeId".into(), "core.note".into()),
                    ("title".into(), "Early note".into()),
                    ("createdAt".into(), "2026-10-16T00:00:00.000Z".into()),
                    ("updatedAt".into(), "2026-10-16T00:00:00.000Z".into()),
                ]),
                hlc: "2026-10-16T00:00:00.000Z:000001:peer-x".to_string(),
                deleted: None,
                origin_device_id: None,
                origin_seq: None,
            },
            origin_device_id: Some("peer-x".to_string()),
        },
    })
    .unwrap();
    // Events are handled in order: once the eviction shows, the frame was too.
    tx.send(TransportEvent::TransportDropped).unwrap();
    wait_for_no_peers(&relay).await;

    assert_eq!(*applied.lock().unwrap(), Vec::<String>::new());
    relay.stop().await;
    drop(relay);
    backend
        .shutdown_for_test(std::time::Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    drop(database);
}
