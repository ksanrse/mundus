//! An edit made on A while B is away reaches B when it connects again.

use super::fixtures::*;
use super::selective_sync::selective_object_entity;
use ::domain::sync_storage::{PeerProgressPort, SyncEntityMutationPort};
use kernel::direct_client::{new_direct_client, DirectClient};
use kernel::sync_server::{SyncRuntimeStorage, SyncServer};
use kernel::types::{PeerRecord, SyncEntity};
use std::sync::Arc;
use std::time::Duration;

const NOTE: &str = "offline-note";

#[path = "offline_edit_interrupted_tests.rs"]
mod interrupted;

impl TestStorage {
    /// Runs SQL on a second connection, to set up or lift a storage fault.
    fn execute_sql(&self, batch: &str) {
        self.database
            .open_connection()
            .expect("second connection")
            .execute_batch(batch)
            .expect("test SQL");
    }

    /// Whether this device has recorded that `peer` holds its first snapshot.
    fn snapshot_complete(&self, peer: &str) -> bool {
        self.database
            .open_connection()
            .expect("second connection")
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM ark_feed_initial_snapshot
                  WHERE peer_device_id = ?1 AND complete = 1)",
                [peer],
                |row| row.get::<_, bool>(0),
            )
            .expect("snapshot progress")
    }
}

struct Pair {
    a: Arc<TestStorage>,
    b: Arc<TestStorage>,
    server: SyncServer,
    endpoint_a: String,
    port: u16,
}

impl Pair {
    async fn start() -> Self {
        let (a, endpoint_a) = make_storage_with_identity("device-a").await;
        let (b, endpoint_b) = make_storage_with_identity("device-b").await;
        pair_storages(&a, "device-a", &endpoint_a, &b, "device-b", &endpoint_b).await;
        a.apply_entity(&note("Before", 1)).await.unwrap();
        let server = SyncServer::new(a.arc() as Arc<dyn SyncRuntimeStorage>);
        let address = server
            .start_with_addr(
                "space-offline",
                "device-a",
                Some("Alpha"),
                None,
                "127.0.0.1:0",
            )
            .await
            .unwrap();
        server.set_own_addresses(vec![address.to_string()]).await;
        let port = address.port();
        Self {
            a,
            b,
            server,
            endpoint_a,
            port,
        }
    }

    fn connect_b(&self) -> Arc<DirectClient> {
        self.connect(&self.b, "device-b")
    }

    fn connect(&self, storage: &Arc<TestStorage>, device_id: &str) -> Arc<DirectClient> {
        let client = Arc::new(new_direct_client(
            storage.arc() as Arc<dyn SyncRuntimeStorage>,
            PeerRecord {
                device_id: "device-a".into(),
                device_name: "Alpha".into(),
                addresses: vec![format!("127.0.0.1:{}", self.port)],
                last_seen: chrono::Utc::now().to_rfc3339(),
                last_address: None,
                platform: None,
                app_version: None,
            },
            device_id.into(),
            device_id.into(),
            "space-offline".into(),
            Vec::new(),
            None,
        ));
        client.start();
        client
    }

    async fn stop(self) {
        self.server.stop().await;
        self.a.shutdown().await;
        self.b.shutdown().await;
    }
}

fn note(title: &str, counter: u64) -> SyncEntity {
    selective_object_entity(NOTE, "core.note", title, counter)
}

fn has_title(entities: &[SyncEntity], title: &str) -> bool {
    entities.iter().any(|entity| {
        entity.id == NOTE
            && entity.data.get("title").and_then(|value| value.as_str()) == Some(title)
    })
}

async fn wait_until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !done().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting until {what}"));
}

async fn edit_offline_then_reconnect(pair: &Pair) {
    pair.a.apply_entity(&note("After", 7)).await.unwrap();
    let client = pair.connect_b();
    wait_for_entities(pair.b.as_ref(), |entities| has_title(entities, "After")).await;
    client.stop_and_join().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn edit_made_while_the_peer_was_away_arrives_on_reconnect() {
    let pair = Pair::start().await;
    let client = pair.connect_b();
    wait_until("the first snapshot completes", async || {
        pair.a.snapshot_complete("device-b")
    })
    .await;
    client.stop_and_join().await;

    edit_offline_then_reconnect(&pair).await;
    pair.stop().await;
}

/// A never records a snapshot as complete, so its committed feed never starts
/// and the snapshot alone has to carry the edit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn edit_arrives_in_the_snapshot_when_its_ack_is_lost() {
    let pair = Pair::start().await;
    pair.a.execute_sql(
        "CREATE TRIGGER lose_snapshot_ack
         BEFORE UPDATE OF complete ON ark_feed_initial_snapshot WHEN NEW.complete = 1
         BEGIN SELECT RAISE(ABORT, 'snapshot ack lost'); END;",
    );
    let client = pair.connect_b();
    // B saves its progress just before it acknowledges.
    wait_until("B saves the snapshot progress", async || {
        pair.b
            .load_version_vector()
            .await
            .unwrap()
            .contains_key(NOTE)
    })
    .await;
    client.stop_and_join().await;

    edit_offline_then_reconnect(&pair).await;
    assert!(!pair.a.snapshot_complete("device-b"));
    pair.stop().await;
}
