#![allow(clippy::unwrap_used)]

//! Integration tests for pairing-derived negotiation authentication
//! (`SyncSession::pairing_negotiation_authenticated` and its use in the
//! Hello arm): no-secret mgmt negotiation for paired peers, base-compatible
//! behavior towards peers without the signal, stranger/key-mismatch refusal,
//! and the legacy shared-secret path.

use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::mpsc;

use ::domain::sync_contracts::peer_control::{PeerControlSendOutcome, PeerSessionControl};
use ::domain::sync_contracts::protocol_negotiation::{
    compute_hello_auth_hmac, compute_negotiation_offer_hmac, generate_auth_nonce,
    ProtocolCapability, ProtocolOffer,
};
use ::domain::sync_contracts::wire::{LanSyncMessage, PROTOCOL_VERSION};

use crate::db::SqliteStorageBackend;
use crate::replication_storage::PeerIdentityBackend;
use crate::sync_server::SyncRuntimeStorage;
use crate::sync_session::{SyncSession, SyncSessionConfig};
use crate::sync_transport::{PeerSessionTransport, SyncTransport, TransportEvent};

struct StubTransport {
    event_tx: StdMutex<Option<mpsc::UnboundedSender<TransportEvent>>>,
    sent: StdMutex<Vec<LanSyncMessage>>,
}

#[async_trait::async_trait]
impl SyncTransport for StubTransport {
    async fn start(&self, event_tx: mpsc::UnboundedSender<TransportEvent>) -> Result<(), String> {
        *self.event_tx.lock().unwrap() = Some(event_tx);
        Ok(())
    }
    fn send(&self, msg: LanSyncMessage) -> Result<(), String> {
        self.sent.lock().unwrap().push(msg);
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

struct Fixture {
    relay: Arc<SyncSession>,
    transport: Arc<StubTransport>,
    tx: mpsc::UnboundedSender<TransportEvent>,
    backend: Arc<SqliteStorageBackend>,
    database: ::store::test_support::TestDatabase,
}

async fn fixture(auth_secret: Option<String>) -> Fixture {
    let database = ::store::test_support::TestDatabase::create().unwrap();
    let backend = Arc::new(
        SqliteStorageBackend::open_for_test(database.path().to_str().unwrap().to_owned())
            .await
            .unwrap(),
    );
    backend.set_device_id("me").unwrap();
    let transport = Arc::new(StubTransport {
        event_tx: StdMutex::new(None),
        sent: StdMutex::new(Vec::new()),
    });
    let relay = SyncSession::with_peer_transport(
        backend.clone() as Arc<dyn SyncRuntimeStorage>,
        SyncSessionConfig {
            relay_url: String::new(),
            relay_api_key: None,
            space_id: "s".to_string(),
            device_id: "me".to_string(),
            device_name: "Me".to_string(),
            auth_secret,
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
    Fixture {
        relay,
        transport,
        tx,
        backend,
        database,
    }
}

impl Fixture {
    async fn enroll(&self, device_id: &str) -> String {
        let endpoint = iroh::SecretKey::generate().public().to_string();
        self.backend
            .enroll_paired_device("me", device_id, &endpoint)
            .await
            .unwrap();
        endpoint
    }

    fn send_hello(
        &self,
        device_id: &str,
        endpoint: &str,
        offer: &ProtocolOffer,
        secret: Option<&str>,
    ) {
        let (auth_nonce, auth_hmac, negotiation_hmac) = match secret {
            Some(secret) => {
                let nonce = generate_auth_nonce();
                (
                    Some(nonce.clone()),
                    Some(compute_hello_auth_hmac(secret, "s", device_id, &nonce)),
                    Some(compute_negotiation_offer_hmac(
                        secret, "s", device_id, &nonce, offer,
                    )),
                )
            }
            None => (None, None, None),
        };
        self.tx
            .send(TransportEvent::MessageReceivedFromTransport {
                from_device_id: device_id.to_string(),
                transport_public_key: endpoint.to_owned(),
                msg: LanSyncMessage::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    device_id: device_id.to_string(),
                    device_name: "Peer".to_string(),
                    space_id: "s".to_string(),
                    addresses: None,
                    auth_nonce,
                    auth_hmac,
                    platform: None,
                    app_version: None,
                    supported_protocol_versions: Some(offer.version_ids()),
                    supported_capabilities: Some(offer.capability_ids()),
                    negotiated_capabilities: None,
                    negotiation_hmac,
                },
            })
            .unwrap();
    }

    async fn negotiated(
        &self,
        device_id: &str,
    ) -> Option<::domain::sync_contracts::protocol_negotiation::NegotiatedProtocol> {
        let peers = self.relay.peers.lock().await;
        peers
            .get(device_id)
            .and_then(|peer| peer.negotiated_protocol.clone())
    }

    fn sent_rejections(&self) -> Vec<LanSyncMessage> {
        self.transport
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|msg| matches!(msg, LanSyncMessage::ProtocolRejected { .. }))
            .cloned()
            .collect()
    }

    async fn shutdown(self) {
        self.relay.stop().await;
        drop(self.relay);
        self.backend
            .shutdown_for_test(std::time::Instant::now() + std::time::Duration::from_secs(5))
            .await
            .unwrap();
        drop(self.database);
    }
}

fn full_offer(with_signal: bool) -> ProtocolOffer {
    let offer = ProtocolOffer::current_with_registry_history(true)
        .with_task_merge_bootstrap_v2()
        .with_mgmt_v1();
    if with_signal {
        offer.with_pairing_negotiation_auth()
    } else {
        offer
    }
}

async fn wait_for_peer(relay: &SyncSession, device_id: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        while relay
            .get_connected_peer_entries()
            .await
            .iter()
            .all(|peer| peer.device_id != device_id)
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("peer never registered");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paired_peer_negotiates_mgmt_without_any_secret() {
    let f = fixture(None).await;
    let endpoint = f.enroll("peer-x").await;
    f.send_hello("peer-x", &endpoint, &full_offer(true), None);
    wait_for_peer(&f.relay, "peer-x").await;
    let negotiated = f.negotiated("peer-x").await.expect("negotiated");
    assert!(
        negotiated
            .capabilities
            .contains(&ProtocolCapability::MgmtV1),
        "pairing-authenticated negotiation must select mgmt_v1: {negotiated:?}"
    );
    assert!(f.sent_rejections().is_empty());
    f.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peer_without_the_signal_negotiates_exactly_like_before() {
    let f = fixture(None).await;
    let endpoint = f.enroll("peer-x").await;
    f.send_hello("peer-x", &endpoint, &full_offer(false), None);
    wait_for_peer(&f.relay, "peer-x").await;
    let negotiated = f.negotiated("peer-x").await.expect("negotiated");
    assert!(negotiated
        .capabilities
        .contains(&ProtocolCapability::RegistryHistoryV1));
    assert!(
        !negotiated
            .capabilities
            .contains(&ProtocolCapability::MgmtV1),
        "a peer without the pairing-auth signal must not gain mgmt_v1: {negotiated:?}"
    );
    assert!(f.sent_rejections().is_empty());
    f.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stranger_with_the_signal_is_parked_for_consent_not_authenticated() {
    let f = fixture(None).await;
    let endpoint = iroh::SecretKey::generate().public().to_string();
    f.send_hello("stranger-x", &endpoint, &full_offer(true), None);
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        while f.relay.pending_pairing_requests().await.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("stranger never parked");
    assert!(f.negotiated("stranger-x").await.is_none());
    assert!(f
        .relay
        .get_connected_peer_entries()
        .await
        .iter()
        .all(|peer| peer.device_id != "stranger-x"));
    f.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mismatched_connection_key_is_refused_even_with_the_signal() {
    let f = fixture(None).await;
    let _enrolled = f.enroll("peer-x").await;
    let wrong_endpoint = iroh::SecretKey::generate().public().to_string();
    f.send_hello("peer-x", &wrong_endpoint, &full_offer(true), None);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(f.negotiated("peer-x").await.is_none());
    assert!(f.relay.pending_pairing_requests().await.is_empty());
    assert!(f.sent_rejections().is_empty());
    f.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pairing_auth_overrides_a_mismatched_legacy_secret() {
    // The re-admission failure mode being eliminated: the local secret changed
    // (or was added) after pairing. Pairing trust stays authoritative, so the
    // Hello is admitted and no InvalidSelectionProof rejection is sent.
    let f = fixture(Some("correct-secret".to_string())).await;
    let endpoint = f.enroll("peer-x").await;
    f.send_hello("peer-x", &endpoint, &full_offer(true), Some("wrong-secret"));
    wait_for_peer(&f.relay, "peer-x").await;
    let negotiated = f.negotiated("peer-x").await.expect("negotiated");
    assert!(
        negotiated
            .capabilities
            .contains(&ProtocolCapability::MgmtV1),
        "pairing auth must override the mismatched legacy secret: {negotiated:?}"
    );
    assert!(f.sent_rejections().is_empty());
    f.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn legacy_shared_secret_still_authenticates_without_the_signal() {
    let f = fixture(Some("shared-secret".to_string())).await;
    let endpoint = f.enroll("peer-x").await;
    f.send_hello(
        "peer-x",
        &endpoint,
        &full_offer(false),
        Some("shared-secret"),
    );
    wait_for_peer(&f.relay, "peer-x").await;
    let negotiated = f.negotiated("peer-x").await.expect("negotiated");
    assert!(
        negotiated
            .capabilities
            .contains(&ProtocolCapability::MgmtV1),
        "the legacy secret path must keep working: {negotiated:?}"
    );
    assert!(f.sent_rejections().is_empty());
    f.shutdown().await;
}
