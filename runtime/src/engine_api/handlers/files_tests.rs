// Test assertions: a failed setup step should fail the test.
#![allow(clippy::unwrap_used)]

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::engine_api::{EngineApiServer, API_VERSION_HEADER, CLIENT_PID_HEADER};
use crate::protocol_version::API_VERSION;

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

struct Api {
    dir: tempfile::TempDir,
    port: u16,
    token: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Api {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn api() -> Api {
    let token = "t".repeat(64);
    let dispatcher = crate::engine_dispatch::EngineDispatcher::with_cleanup(
        std::sync::Arc::new(|_| Box::pin(async { Ok(serde_json::Value::Null) })),
        std::sync::Arc::new(|_| {}),
    );
    let (dir, server) = EngineApiServer::bind_with_test_dispatcher(
        token.clone(),
        std::sync::Arc::new(dispatcher),
        std::time::Duration::from_secs(5),
    )
    .await
    .unwrap();
    Api {
        dir,
        port: server.port(),
        token,
        task: tokio::spawn(async move { server.run().await.unwrap() }),
    }
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

impl Api {
    fn head(&self, method: &str, path: &str, token: &str, length: usize) -> String {
        format!(
            "{method} {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nauthorization: Bearer {token}\r\n\
             {CLIENT_PID_HEADER}: {}\r\n{API_VERSION_HEADER}: {API_VERSION}\r\n\
             content-length: {length}\r\nconnection: close\r\n\r\n",
            std::process::id(),
        )
    }

    async fn send(&self, head: String, body: &[u8]) -> Reply {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", self.port))
            .await
            .unwrap();
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(body).await.unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.unwrap();
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap();
        let head = String::from_utf8_lossy(&raw[..split]).to_lowercase();
        Reply {
            status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
            head,
            body: raw[split + 4..].to_vec(),
        }
    }

    async fn put(&self, body: &[u8]) -> Reply {
        let head = self.head("PUT", "/v1/files", &self.token, body.len());
        self.send(head, body).await
    }

    async fn get(&self, address: &str) -> Reply {
        let path = format!("/v1/files/{address}");
        self.send(self.head("GET", &path, &self.token, 0), b"")
            .await
    }

    fn stored_entries(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("files"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    }
}

#[tokio::test]
async fn an_uploaded_file_is_served_back_byte_for_byte() {
    let api = api().await;
    let put = api.put(b"abc").await;
    assert_eq!(put.status, 200);
    assert_eq!(
        put.json(),
        serde_json::json!({ "ok": true, "data": { "sha256": ABC, "sizeBytes": 3 } })
    );
    assert_eq!(api.put(b"abc").await.json(), put.json());

    let got = api.get(ABC).await;
    assert_eq!(got.status, 200);
    assert_eq!(got.body, b"abc");
    assert!(got.head.contains("content-length: 3\r\n"), "{}", got.head);
    assert!(got.head.contains("content-type: application/octet-stream"));

    let large: Vec<u8> = (0..5 * 1024 * 1024_u32).map(|i| (i % 251) as u8).collect();
    let hash = api.put(&large).await.json()["data"]["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(api.get(&hash).await.body, large);
}

#[tokio::test]
async fn files_need_the_bearer_token() {
    let api = api().await;
    api.put(b"abc").await;
    let wrong = "w".repeat(64);
    let put = api.head("PUT", "/v1/files", &wrong, 0);
    assert_eq!(api.send(put, b"").await.status, 401);
    let get = api.head("GET", &format!("/v1/files/{ABC}"), &wrong, 0);
    assert_eq!(api.send(get, b"").await.status, 401);
}

#[tokio::test]
async fn bad_addresses_and_missing_files_are_told_apart() {
    let api = api().await;
    std::fs::write(api.dir.path().join("secret"), b"secret").unwrap();
    assert_eq!(api.get(ABC).await.status, 404);
    for bad in ["", "abc", "../secret", "..%2Fsecret", &ABC.to_uppercase()] {
        let reply = api.get(bad).await;
        assert_eq!(reply.status, 400, "{bad}");
    }
}

#[tokio::test]
async fn refused_and_broken_uploads_leave_nothing() {
    let api = api().await;
    assert_eq!(api.put(b"").await.status, 400);

    let too_long = api.head("PUT", "/v1/files", &api.token, 64 * 1024 * 1024 + 1);
    assert_eq!(api.send(too_long, b"").await.status, 413);

    // The client goes away before the declared length has arrived.
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", api.port))
        .await
        .unwrap();
    let head = api.head("PUT", "/v1/files", &api.token, 1000);
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(b"half").await.unwrap();
    wait_until(|| api.stored_entries() == 1).await;
    drop(stream);
    wait_until(|| api.stored_entries() == 0).await;
}

/// A chunked body declares no length, so only counting can stop it.
#[tokio::test]
async fn an_oversized_chunked_upload_is_cut_off() {
    let api = api().await;
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", api.port))
        .await
        .unwrap();
    let (mut read, mut write) = stream.into_split();
    let head = api
        .head("PUT", "/v1/files", &api.token, 0)
        .replace("content-length: 0", "transfer-encoding: chunked");
    let writer = tokio::spawn(async move {
        write.write_all(head.as_bytes()).await.unwrap();
        let mut chunk = b"10000\r\n".to_vec();
        chunk.resize(chunk.len() + 0x10000, 0);
        chunk.extend_from_slice(b"\r\n");
        for _ in 0..=64 * 16 {
            if write.write_all(&chunk).await.is_err() {
                break;
            }
        }
        write
    });
    let mut status = [0; 12];
    read.read_exact(&mut status).await.unwrap();
    assert_eq!(&status, b"HTTP/1.1 413");
    writer.abort();
    wait_until(|| api.stored_entries() == 0).await;
}

async fn wait_until(condition: impl Fn() -> bool) {
    for _ in 0..500 {
        if condition() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("condition was never met");
}
