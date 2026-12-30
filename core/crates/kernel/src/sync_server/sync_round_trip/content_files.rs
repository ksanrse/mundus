use super::fixtures::*;
use ::domain::replication_storage::PeerIdentityBackend;
use ::domain::sync_policy::{SyncProfile, SyncProfileRule};
use ::domain::sync_storage::{SyncContentFilePort, SyncEntityMutationPort};
use ::store::content_files::ContentHash;
use futures_util::{SinkExt, StreamExt};
use kernel::direct_client::new_direct_client;
use kernel::sync_server::{SyncRuntimeStorage, SyncServer};
use kernel::types::{PeerRecord, SyncEntity};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::broadcast::error::TryRecvError;
use tokio_tungstenite::tungstenite::Message;

#[path = "content_files_load.rs"]
mod load;

const SPACE: &str = "space-files";

struct Device {
    id: &'static str,
    endpoint: String,
    storage: Arc<TestStorage>,
}

impl Device {
    async fn new(id: &'static str) -> Self {
        let (storage, endpoint) = make_storage_with_identity(id).await;
        Self {
            id,
            endpoint,
            storage,
        }
    }

    async fn pair(&self, other: &Self) {
        pair_storages(
            &self.storage,
            self.id,
            &self.endpoint,
            &other.storage,
            other.id,
            &other.endpoint,
        )
        .await;
    }

    fn put(&self, seed: u8, len: usize) -> ContentHash {
        let bytes: Vec<u8> = (0..len).map(|i| seed ^ (i % 251) as u8).collect();
        let mut file = self.storage.files().begin().unwrap();
        file.write(&bytes).unwrap();
        file.commit().unwrap().hash
    }

    async fn note(&self, id: &str, counter: u64, file: Option<&ContentHash>) {
        self.storage
            .apply_entity(&note(id, counter, self.id, file))
            .await
            .unwrap();
    }

    fn has(&self, hash: &ContentHash) -> bool {
        self.storage.files().path(hash).exists()
    }

    async fn serve(&self) -> (Arc<SyncServer>, u16) {
        let server = Arc::new(SyncServer::new(
            self.storage.arc() as Arc<dyn SyncRuntimeStorage>
        ));
        let port = pick_port().await;
        let address = format!("127.0.0.1:{port}");
        server
            .start_with_addr(
                SPACE,
                self.id,
                Some(self.id),
                Some(vec![address.clone()]),
                &address,
            )
            .await
            .unwrap();
        (server, port)
    }

    fn connect(&self, to: &Self, port: u16) -> Arc<::sync::DirectClient> {
        let client = Arc::new(new_direct_client(
            self.storage.arc() as Arc<dyn SyncRuntimeStorage>,
            PeerRecord {
                device_id: to.id.into(),
                device_name: to.id.into(),
                addresses: vec![format!("127.0.0.1:{port}")],
                last_seen: chrono::Utc::now().to_rfc3339(),
                last_address: None,
                platform: None,
                app_version: None,
            },
            self.id.into(),
            self.id.into(),
            SPACE.into(),
            Vec::new(),
            None,
        ));
        client.start();
        client
    }
}

/// Stop the databases, so that Windows lets the temporary directories go.
async fn close<const N: usize>(devices: [Device; N]) {
    for device in devices {
        device.storage.shutdown().await;
    }
}

fn note(id: &str, counter: u64, device: &str, file: Option<&ContentHash>) -> SyncEntity {
    let mut entity = note_object_entity(id, id, device, counter);
    if let Some(hash) = file {
        entity.data.insert(
            "contentJson".into(),
            json!({"type": "doc", "content": [
                {"type": "image", "attrs": {"src": format!("mundus://image/{hash}")}}
            ]}),
        );
    }
    entity
}

/// The limit only ends a test that hangs. It has to stay above the waits a
/// healthy exchange makes (a relay refuses twice: 5 s, then 10 s) and below the
/// 60 s after which an unanswered request is repeated, so that a lost frame
/// still fails the test.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let waited = tokio::time::timeout(Duration::from_secs(45), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "timed out waiting for {what}");
}

/// Every file under `files/`, temporary ones included.
fn stored_files(device: &Device) -> Vec<String> {
    let probe = ContentHash::parse(&"0".repeat(64)).unwrap();
    let path = device.storage.files().path(&probe);
    let mut pending = vec![path.parent().unwrap().parent().unwrap().to_owned()];
    let mut names = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                pending.push(entry.path());
            } else {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    names
}

enum Pass {
    Forward(String),
    Delay(String),
    /// Client frames that stay behind until the first content file frame has
    /// passed them; from then on they are forwarded at once.
    Hold(String),
    Cut,
}

/// A WebSocket hop between client and server that can see and break frames.
/// The log holds each forwarded frame.
async fn proxy(
    upstream: u16,
    rule: impl Fn(String) -> Pass + Send + Sync + 'static,
) -> (u16, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let rule = Arc::new(rule);
    let log = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen = Arc::clone(&log);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (rule, seen) = (Arc::clone(&rule), Arc::clone(&seen));
            tokio::spawn(async move {
                let client = tokio_tungstenite::accept_async(stream).await.unwrap();
                let (server, _) =
                    tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{upstream}"))
                        .await
                        .unwrap();
                let (mut to_client, mut from_client) = client.split();
                let (mut to_server, mut from_server) = server.split();
                let (mut held, mut released) = (Vec::<String>::new(), false);
                loop {
                    let (message, upward) = tokio::select! {
                        message = from_client.next() => (message, true),
                        message = from_server.next() => (message, false),
                    };
                    let Some(Ok(mut message)) = message else {
                        break;
                    };
                    if let Message::Text(text) = &message {
                        let text = match rule(text.to_string()) {
                            Pass::Forward(text) => text,
                            Pass::Delay(text) => {
                                tokio::time::sleep(Duration::from_millis(200)).await;
                                text
                            }
                            Pass::Hold(text) => {
                                if upward && !released {
                                    held.push(text);
                                    continue;
                                }
                                text
                            }
                            Pass::Cut => break,
                        };
                        seen.lock()
                            .unwrap()
                            .push(serde_json::from_str(&text).unwrap());
                        message = Message::Text(text.into());
                    }
                    let sent = if upward {
                        to_server.send(message).await
                    } else {
                        to_client.send(message).await
                    };
                    if sent.is_err() {
                        break;
                    }
                    let passed_by = upward
                        && seen
                            .lock()
                            .unwrap()
                            .last()
                            .is_some_and(|frame| frame["type"] == "content_file");
                    released |= passed_by;
                    for text in held.drain(..if passed_by { held.len() } else { 0 }) {
                        seen.lock()
                            .unwrap()
                            .push(serde_json::from_str(&text).unwrap());
                        // A closed connection shows on the next turn of the loop.
                        let _ = to_server.send(Message::Text(text.into())).await;
                    }
                }
            });
        }
    });
    (port, log)
}

fn frames<'a>(log: &'a [Value], kind: &'a str) -> impl Iterator<Item = &'a Value> {
    log.iter()
        .filter(move |frame| frame["type"] == "content_file" && frame["frame"]["kind"] == kind)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_devices_get_files_while_ordinary_changes_keep_flowing() {
    let mut events = kernel::events::subscribe();
    let (a, b) = (Device::new("device-a").await, Device::new("device-b").await);
    a.pair(&b).await;
    let large = a.put(1, 6 * 1024 * 1024);
    let small = b.put(2, 1000);
    a.note("from-a", 1, Some(&large)).await;
    b.note("from-b", 2, Some(&small)).await;
    let (server, upstream) = a.serve().await;
    let (port, log) = proxy(upstream, |text| {
        if text.contains("\"kind\":\"chunk\"") {
            Pass::Delay(text)
        } else {
            Pass::Forward(text)
        }
    })
    .await;
    let client = b.connect(&a, port);

    until("the first chunk", || {
        frames(&log.lock().unwrap(), "chunk").count() >= 2
    })
    .await;
    a.note("written-during-transfer", 3, None).await;
    server.broadcast_live_change(None).await;
    let delivered = |frame: &Value| {
        frame["type"] == "live_change" && frame.to_string().contains("written-during")
    };
    until("the live change", || {
        log.lock().unwrap().iter().any(delivered)
    })
    .await;
    until("both files", || b.has(&large) && a.has(&small)).await;

    assert_eq!(
        std::fs::read(b.storage.files().path(&large)).unwrap(),
        std::fs::read(a.storage.files().path(&large)).unwrap()
    );
    {
        let log = log.lock().unwrap();
        let change = log.iter().position(delivered).unwrap();
        let last_chunk = log
            .iter()
            .rposition(|frame| frame["frame"]["sha256"] == large.as_str())
            .unwrap();
        assert!(change < last_chunk, "the change waited for the file");
    }
    // The event follows the file onto disk; other tests share the channel.
    let mut announced = Vec::new();
    until("both events", || {
        loop {
            match events.try_recv() {
                Ok(event) if event["event"] == "content_file_available" => {
                    announced.push(event["sha256"].clone());
                }
                Ok(_) | Err(TryRecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
        announced.contains(&json!(large.as_str())) && announced.contains(&json!(small.as_str()))
    })
    .await;
    client.stop_and_join().await;
    server.stop().await;
    close([a, b]).await;
}

/// The client asks for a file as soon as its own snapshot is out, which can be
/// before the server has heard that its snapshot arrived.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_that_arrives_early_is_answered_once_the_session_is_ready() {
    let (a, b) = (Device::new("device-a").await, Device::new("device-b").await);
    a.pair(&b).await;
    let hash = a.put(8, 1000);
    a.note("early", 1, Some(&hash)).await;
    b.note("other", 2, None).await;
    let (server, upstream) = a.serve().await;
    let (port, _log) = proxy(upstream, |text| {
        if text.contains("\"type\":\"sync_ack\"") {
            Pass::Hold(text)
        } else {
            Pass::Forward(text)
        }
    })
    .await;
    let client = b.connect(&a, port);

    until("the file asked for early", || b.has(&hash)).await;
    client.stop_and_join().await;
    server.stop().await;
    close([a, b]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_reaches_the_third_device_through_the_server() {
    let (hub, a, b) = (
        Device::new("device-hub").await,
        Device::new("device-a").await,
        Device::new("device-b").await,
    );
    hub.pair(&a).await;
    hub.pair(&b).await;
    let (server, port) = hub.serve().await;
    let second = b.connect(&hub, port);
    let hash = a.put(3, 700_000);
    a.note("travels", 1, Some(&hash)).await;
    let first = a.connect(&hub, port);

    until("the file on the third device", || b.has(&hash)).await;
    assert!(hub.has(&hash));
    first.stop_and_join().await;
    second.stop_and_join().await;
    server.stop().await;
    close([hub, a, b]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_broken_connection_and_damaged_chunks_never_leave_a_wrong_file() {
    let (a, b) = (Device::new("device-a").await, Device::new("device-b").await);
    a.pair(&b).await;
    let hash = a.put(4, 2 * 1024 * 1024);
    a.note("damaged", 1, Some(&hash)).await;
    let (server, upstream) = a.serve().await;
    let chunks = Arc::new(Mutex::new(0));
    let sent = Arc::clone(&chunks);
    let (port, log) = proxy(upstream, move |text| {
        if !text.contains("\"kind\":\"chunk\"") {
            return Pass::Forward(text);
        }
        let mut chunks = sent.lock().unwrap();
        *chunks += 1;
        let mut frame: Value = serde_json::from_str(&text).unwrap();
        match *chunks {
            // The connection drops in the middle of the first transfer.
            3 => return Pass::Cut,
            // Then one chunk arrives with other bytes of the right length,
            5 => {
                let data = frame["frame"]["data"].as_str().unwrap();
                frame["frame"]["data"] = json!(format!("////{}", &data[4..]));
            }
            // and later one that claims another file size.
            13 => frame["frame"]["total_size"] = json!(10),
            _ => {}
        }
        Pass::Forward(frame.to_string())
    })
    .await;
    let client = b.connect(&a, port);
    until("the cut", || *chunks.lock().unwrap() >= 3).await;
    client.stop_and_join().await;
    assert_eq!(stored_files(&b), Vec::<String>::new());
    // A direct client forgets the dialled address after admission, so the
    // reconnection is a new client.
    let client = b.connect(&a, port);

    until("the file", || b.has(&hash)).await;
    assert_eq!(stored_files(&b), [hash.to_string()]);
    assert!(
        frames(&log.lock().unwrap(), "chunk").count() > 16,
        "both damaged transfers were repeated"
    );
    client.stop_and_join().await;
    server.stop().await;
    close([a, b]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_without_the_capability_syncs_as_before() {
    let (a, b) = (Device::new("device-a").await, Device::new("device-b").await);
    a.pair(&b).await;
    let hash = a.put(5, 1000);
    a.note("old-peer", 1, Some(&hash)).await;
    let (server, upstream) = a.serve().await;
    let (port, log) = proxy(upstream, |text| {
        Pass::Forward(text.replace("\"content_files_v1\"", "\"unknown_to_this_peer\""))
    })
    .await;
    let client = b.connect(&a, port);

    until("the note", || {
        log.lock()
            .unwrap()
            .iter()
            .any(|frame| frame["type"] == "sync_changes" && frame.to_string().contains("old-peer"))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(!log
        .lock()
        .unwrap()
        .iter()
        .any(|frame| frame["type"] == "content_file"));
    assert!(!b.has(&hash));
    client.stop_and_join().await;
    server.stop().await;
    close([a, b]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn knowing_a_hash_does_not_get_a_file_the_policy_withholds() {
    let (a, b) = (Device::new("device-a").await, Device::new("device-b").await);
    a.pair(&b).await;
    let hash = a.put(6, 1000);
    a.note("private", 1, Some(&hash)).await;
    let tasks_only = SyncProfile {
        profile_id: "tasks-only".into(),
        device_id: b.id.into(),
        revision: 1,
        name: "tasks only".into(),
        active: true,
        rules: vec![SyncProfileRule {
            resource_kind: "type".into(),
            resource_id: "core.task".into(),
            mode: ::domain::selective_sync::SyncMode::Full,
            filter: ::domain::selective_sync::FilterV1::match_all(),
        }],
    };
    a.storage
        .accept_peer_sync_policy(b.id, 1, &tasks_only.digest(), true, &tasks_only.rules)
        .await
        .unwrap();
    // B names the file in a note of its own, as if it had guessed the hash.
    b.note("guess", 2, Some(&hash)).await;
    let (server, upstream) = a.serve().await;
    let (port, log) = proxy(upstream, Pass::Forward).await;
    let client = b.connect(&a, port);

    until("a refusal", || {
        frames(&log.lock().unwrap(), "unavailable").count() > 0
    })
    .await;
    assert_eq!(frames(&log.lock().unwrap(), "chunk").count(), 0);
    assert!(!b.has(&hash));
    let chunk = |peer| a.storage.content_file_chunk(peer, hash.as_str(), 0, None);
    assert!(chunk("device-b").await.unwrap().is_none());
    assert!(chunk("device-c").await.unwrap().is_some());
    client.stop_and_join().await;
    server.stop().await;
    close([a, b]).await;
}
