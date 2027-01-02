use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;

fn gzip_bytes(input: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(input).expect("gzip write");
    encoder.finish().expect("gzip finish")
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0_u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).await.expect("read request");
        if n == 0 {
            break None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break Some(pos + 4);
        }
    };
    let Some(end) = header_end else {
        return String::from_utf8_lossy(&buf).into_owned();
    };
    let headers = String::from_utf8_lossy(&buf[..end]).into_owned();
    let content_len = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    while buf.len() < end + content_len {
        let n = stream.read(&mut tmp).await.expect("read body");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    headers
}

#[test]
fn safe_query_path_rejects_traversal_and_urls() {
    assert!(is_safe_query_path("common/getSyncVersions"));
    assert!(is_safe_query_path("path/getMotionPathByVersion"));
    assert!(!is_safe_query_path(""));
    assert!(!is_safe_query_path("/absolute"));
    assert!(!is_safe_query_path("../escape"));
    assert!(!is_safe_query_path("https://evil.example/a"));
    assert!(!is_safe_query_path("common/a?foo=1"));
}

#[test]
fn summarize_page_counts_records_and_deletions() {
    let page = json!({
        "resultCode": 0,
        "currentVersion": 42,
        "detailInfos": [{ "id": 1 }, { "id": 2 }],
        "deleteInfos": [{ "id": 3 }]
    });
    let summary = summarize_page(&page).expect("summary");
    assert_eq!(summary.current_version, Some(42));
    assert_eq!(summary.count, 3);
}

#[test]
fn decode_response_body_decompresses_gzip_and_rejects_zip_bomb() {
    let payload = br#"{"resultCode":0,"currentVersion":7}"#;
    let plain = decode_response_body(payload.to_vec(), None, "sport/test").expect("plain");
    assert_eq!(plain, payload);

    let identity =
        decode_response_body(payload.to_vec(), Some("identity"), "sport/test").expect("identity");
    assert_eq!(identity, payload);

    let gz = gzip_bytes(payload);
    let decompressed = decode_response_body(gz, Some("gzip"), "sport/test").expect("gzip decoded");
    assert_eq!(decompressed, payload);

    let bomb = gzip_bytes(&vec![b'a'; MAX_PAGE_BYTES + 1]);
    let err = decode_response_body(bomb, Some("gzip"), "sport/test").expect_err("must reject");
    match err {
        BodyError::Fatal(msg) => assert!(msg.contains("32 MiB"), "unexpected error: {msg}"),
        BodyError::Transient(msg) => panic!("expected fatal error, got transient: {msg}"),
    }

    let unsupported =
        decode_response_body(payload.to_vec(), Some("br"), "sport/test").expect_err("must reject");
    match unsupported {
        BodyError::Fatal(msg) => {
            assert!(msg.contains("Content-Encoding"), "unexpected error: {msg}")
        }
        BodyError::Transient(msg) => panic!("expected fatal error, got transient: {msg}"),
    }
}

#[tokio::test]
async fn fetch_url_with_retry_accepts_gzip_and_retries_truncated_body() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_srv = Arc::clone(&attempts);
    let saw_gzip = Arc::new(AtomicUsize::new(0));
    let saw_gzip_srv = Arc::clone(&saw_gzip);

    let server = tokio::spawn(async move {
        let ok_body = gzip_bytes(br#"{"resultCode":0,"currentVersion":11}"#);
        for idx in 0..2 {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let headers = read_http_request(&mut socket).await;
            if headers
                .to_ascii_lowercase()
                .contains("accept-encoding: gzip")
            {
                saw_gzip_srv.fetch_add(1, Ordering::SeqCst);
            }
            attempts_srv.fetch_add(1, Ordering::SeqCst);
            if idx == 0 {
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 5000\r\nConnection: close\r\n\r\n{\"partial\":",
                    )
                    .await
                    .expect("write partial");
                socket.shutdown().await.expect("shutdown");
            } else {
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    ok_body.len()
                );
                socket.write_all(head.as_bytes()).await.expect("write head");
                socket.write_all(&ok_body).await.expect("write body");
                socket.shutdown().await.expect("shutdown");
            }
        }
    });

    let client = engine_base::http::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client");
    let url = format!("http://{addr}/dataQuery/sport/getSportsDataByVersion");
    let result = fetch_url_with_retry(
        &client,
        &url,
        "sport/getSportsDataByVersion",
        "uid-test",
        &json!({ "version": 0 }),
        &[Duration::ZERO, Duration::ZERO],
        &[],
    )
    .await
    .expect("should succeed on retry");
    server.await.expect("server join");

    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(saw_gzip.load(Ordering::SeqCst), 2);
    let parsed: Value = serde_json::from_slice(&result).expect("valid json");
    assert_eq!(parsed["currentVersion"], 11);
}

#[tokio::test]
async fn fetch_url_with_retry_retries_503_but_fails_fast_on_400() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let attempts_503 = Arc::new(AtomicUsize::new(0));
    let attempts_503_srv = Arc::clone(&attempts_503);

    let server_503 = tokio::spawn(async move {
        for idx in 0..2 {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let _ = read_http_request(&mut socket).await;
            attempts_503_srv.fetch_add(1, Ordering::SeqCst);
            let resp = if idx == 0 {
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .as_slice()
            } else {
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 16\r\nConnection: close\r\n\r\n{\"resultCode\":0}"
                    .as_slice()
            };
            socket.write_all(resp).await.expect("write");
            socket.shutdown().await.expect("shutdown");
        }
    });

    let client = engine_base::http::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client");
    let url = format!("http://{addr}/dataQuery/sport/test");
    let ok = fetch_url_with_retry(
        &client,
        &url,
        "sport/test",
        "uid",
        &json!({}),
        &[Duration::ZERO],
        &[],
    )
    .await
    .expect("503 should retry and succeed");
    server_503.await.expect("join 503");
    assert_eq!(attempts_503.load(Ordering::SeqCst), 2);
    assert_eq!(ok, br#"{"resultCode":0}"#);

    let listener_400 = TcpListener::bind("127.0.0.1:0").await.expect("bind 400");
    let addr_400 = listener_400.local_addr().expect("addr 400");
    let attempts_400 = Arc::new(AtomicUsize::new(0));
    let attempts_400_srv = Arc::clone(&attempts_400);
    let server_400 = tokio::spawn(async move {
        let (mut socket, _) = listener_400.accept().await.expect("accept 400");
        let _ = read_http_request(&mut socket).await;
        attempts_400_srv.fetch_add(1, Ordering::SeqCst);
        socket
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await
            .expect("write 400");
        socket.shutdown().await.expect("shutdown 400");
    });

    let url_400 = format!("http://{addr_400}/dataQuery/sport/test");
    let err = fetch_url_with_retry(
        &client,
        &url_400,
        "sport/test",
        "uid",
        &json!({}),
        &[Duration::ZERO, Duration::ZERO],
        &[],
    )
    .await
    .expect_err("400 must fail fast");
    server_400.await.expect("join 400");
    assert_eq!(attempts_400.load(Ordering::SeqCst), 1);
    assert!(err.contains("400"), "unexpected error: {err}");
}

#[tokio::test]
async fn fetch_url_with_retry_includes_source_error_when_retries_exhausted() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let _ = read_http_request(&mut socket).await;
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 5000\r\nConnection: close\r\n\r\n{\"partial\":",
                )
                .await
                .expect("write partial");
            socket.shutdown().await.expect("shutdown");
        }
    });

    let client = engine_base::http::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client");
    let url = format!("http://{addr}/dataQuery/sport/getSportsDataByVersion");
    let err = fetch_url_with_retry(
        &client,
        &url,
        "sport/getSportsDataByVersion",
        "uid",
        &json!({}),
        &[Duration::ZERO],
        &[],
    )
    .await
    .expect_err("should fail after retries");
    server.await.expect("server join");

    assert!(
        err.contains("error decoding response body: "),
        "expected chained source cause, got: {err}"
    );
}
