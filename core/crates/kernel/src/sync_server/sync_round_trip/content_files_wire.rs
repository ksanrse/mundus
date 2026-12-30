//! The hop between a client and a server that the file tests watch and break,
//! and the waits on what passes through it.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

/// Ends a test that hangs. It has to stay above the waits a healthy exchange
/// makes (a relay refuses twice: 5 s, then 10 s) and below the 60 s after which
/// an unanswered request is repeated.
const SILENCE: Duration = Duration::from_secs(45);

pub(super) async fn until(what: &str, done: impl FnMut() -> bool) {
    until_flowing(&Mutex::default(), what, done).await;
}

/// For transfers whose length depends on the machine: the limit starts again
/// with every frame that passes the proxy.
pub(super) async fn until_flowing(
    log: &Mutex<Vec<Value>>,
    what: &str,
    mut done: impl FnMut() -> bool,
) {
    let (mut passed, mut deadline) = (0, Instant::now() + SILENCE);
    while !done() {
        let now = log.lock().unwrap().len();
        if now > passed {
            (passed, deadline) = (now, Instant::now() + SILENCE);
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// File parts that were asked for more than once.
pub(super) fn repeated_requests(log: &[Value]) -> Vec<String> {
    let mut asked = HashSet::new();
    frames(log, "request")
        .map(|request| request["frame"].to_string())
        .filter(|part| !asked.insert(part.clone()))
        .collect()
}

pub(super) enum Pass {
    Forward(String),
    Delay(String),
    /// Client frames that stay behind until the first content file frame has
    /// passed them; from then on they are forwarded at once.
    Hold(String),
    Cut,
}

/// A WebSocket hop between client and server that can see and break frames.
/// The log holds each forwarded frame.
pub(super) async fn proxy(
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

pub(super) fn frames<'a>(log: &'a [Value], kind: &'a str) -> impl Iterator<Item = &'a Value> {
    log.iter()
        .filter(move |frame| frame["type"] == "content_file" && frame["frame"]["kind"] == kind)
}
