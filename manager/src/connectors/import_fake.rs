//! The fake relay and session helpers shared by the streaming-import session
//! tests (contract v3): a loopback HTTP server that captures every request
//! and answers from a script, plus the client/args/event collectors. Test
//! only — temp dirs and ephemeral ports, no real profile is ever touched.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::import::{ImportProgress, SessionEvent};
use crate::node::tests::{request_complete, token, write_lock, TempDir};
use crate::node::NodeClient;

/// One captured request: the method, the path and the parsed JSON body.
#[derive(Clone, Debug)]
pub(crate) struct Captured {
    pub method: String,
    pub path: String,
    pub body: Value,
}

/// A scripted loopback relay: accepts requests until dropped, captures each
/// one, and answers through the responder closure.
pub(crate) struct FakeRelay {
    port: u16,
    captured: Arc<Mutex<Vec<Captured>>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl FakeRelay {
    pub(crate) fn start(
        responder: impl Fn(&str, &Value) -> (u16, String) + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("local addr").port();
        listener.set_nonblocking(true).expect("nonblocking");
        let captured = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let captured_thread = Arc::clone(&captured);
        let stop_thread = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                        let Some((method, path, body)) = read_request(&mut stream) else {
                            continue;
                        };
                        captured_thread.lock().expect("captured").push(Captured {
                            method,
                            path: path.clone(),
                            body: body.clone(),
                        });
                        let (status, reply) = responder(&path, &body);
                        write_response(&mut stream, status, &reply);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            captured,
            stop,
            handle: Some(handle),
        }
    }

    pub(crate) fn requests(&self) -> Vec<Captured> {
        self.captured.lock().expect("captured").clone()
    }
}

impl Drop for FakeRelay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Read one HTTP request: headers plus the announced body.
pub(crate) fn read_request(stream: &mut std::net::TcpStream) -> Option<(String, String, Value)> {
    let mut received = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => {
                received.extend_from_slice(&chunk[..n]);
                if request_complete(&received) {
                    break;
                }
            }
            Err(_) => return None,
        }
    }
    let text = String::from_utf8_lossy(&received).into_owned();
    let head_end = text.find("\r\n\r\n")?;
    let mut lines = text[..head_end].lines();
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let body: Value = serde_json::from_str(&text[head_end + 4..]).unwrap_or(Value::Null);
    Some((method, path, body))
}

pub(crate) fn write_response(stream: &mut std::net::TcpStream, status: u16, reply: &str) {
    let reason = if status == 200 { "OK" } else { "Error" };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        reply.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(reply.as_bytes());
}

/// A client locked to the fake relay, with the lock file written.
pub(crate) fn relay_client(relay: &FakeRelay, name: &str) -> (TempDir, NodeClient) {
    let dir = TempDir::new(name);
    write_lock(dir.path(), relay.port, &token());
    let client = NodeClient::new(Some(dir.path().to_path_buf()));
    (dir, client)
}

/// Write the import file and build the session args for it.
pub(crate) fn session_args(dir: &TempDir, content: &str, import_id: Option<&str>) -> Value {
    let path = dir.path().join("data.csv");
    std::fs::write(&path, content).expect("write the import file");
    let mut args = json!({
        "node": "device-b",
        "id": "hevy",
        "version": "0.1.0",
        "fileName": "data.csv",
        "totalBytes": content.len(),
        "path": path.to_str().expect("utf-8 path"),
    });
    if let Some(import_id) = import_id {
        args["importId"] = json!(import_id);
        // The UI remembers the windowBytes from the first begin answer and
        // passes them back on resume, so the re-derived windows line up with
        // the target's nextSeq.
        args["windowBytes"] = json!(64);
    }
    args
}

pub(crate) fn collect_events() -> (Arc<Mutex<Vec<String>>>, impl FnMut(SessionEvent)) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    let emit = move |event: SessionEvent| {
        let label = match event {
            SessionEvent::Op(name, Ok(_)) => format!("op:{name}:ok"),
            SessionEvent::Op(name, Err(_)) => format!("op:{name}:err"),
            SessionEvent::Progress(ImportProgress {
                seq,
                received_bytes,
                total_bytes,
                ..
            }) => format!("progress:{seq}:{received_bytes}/{total_bytes}"),
        };
        events_clone.lock().expect("events").push(label);
    };
    (events, emit)
}
