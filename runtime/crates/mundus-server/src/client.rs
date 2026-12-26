//! Minimal HTTP/1.1 client for the loopback control API, used by the
//! `status` / `peers` / `stop` / `pair` subcommands. The bearer token is
//! read from the mode-0600 `mundus-server.lock.json` — it never appears in
//! argv, env or logs, and responses are printed without it.

use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::engine_client::{self, LocalTarget};

/// Bounded client timeouts: a dead or wedged server must surface as an
/// error within a known time, not hang the CLI forever.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) struct ControlClient {
    target: LocalTarget,
}

impl ControlClient {
    pub(crate) fn from_target(target: LocalTarget) -> Self {
        Self { target }
    }

    pub(crate) fn target(&self) -> &LocalTarget {
        &self.target
    }

    pub(crate) async fn get(&self, path: &str) -> Result<Value, String> {
        match &self.target {
            LocalTarget::Server(lock) => {
                self.server_request(lock.http_port, &lock.auth_token, "GET", path, None)
                    .await
            }
            LocalTarget::Engine { lock, data_dir } => {
                engine_client::engine_get(lock, data_dir, path).await
            }
        }
    }

    pub(crate) async fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        match &self.target {
            LocalTarget::Server(lock) => {
                self.server_request(lock.http_port, &lock.auth_token, "POST", path, Some(body))
                    .await
            }
            LocalTarget::Engine { lock, .. } => engine_client::engine_post(lock, path, body).await,
        }
    }

    /// POST returning the raw status line and body for any HTTP status — the
    /// remote `status --node` flow maps management error statuses to its own
    /// exit code instead of collapsing them into a string error.
    pub(crate) async fn post_raw(&self, path: &str, body: &Value) -> Result<(u16, Value), String> {
        match &self.target {
            LocalTarget::Server(lock) => {
                self.server_request_raw(lock.http_port, &lock.auth_token, "POST", path, Some(body))
                    .await
            }
            LocalTarget::Engine { lock, .. } => {
                engine_client::engine_post_raw(lock, path, body).await
            }
        }
    }

    async fn server_request(
        &self,
        http_port: u16,
        auth_token: &str,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let (status, value) = self
            .server_request_raw(http_port, auth_token, method, path, body)
            .await?;
        if status == 401 {
            return Err("control API rejected the bearer token (stale lock file?)".to_string());
        }
        if status / 100 != 2 {
            let message = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown control error");
            return Err(format!("control API returned HTTP {status}: {message}"));
        }
        if value.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(value.get("data").cloned().unwrap_or(Value::Null))
        } else {
            Err(value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("control operation failed")
                .to_string())
        }
    }

    async fn server_request_raw(
        &self,
        http_port: u16,
        auth_token: &str,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Value), String> {
        let payload = body.map(Value::to_string).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {auth_token}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\
             \r\n{payload}",
            payload.len()
        );
        send_http_request(http_port, &request).await
    }
}

pub(crate) async fn send_http_request(port: u16, request: &str) -> Result<(u16, Value), String> {
    let mut stream = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio::net::TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    .map_err(|_| {
        format!(
            "control API on 127.0.0.1:{port} did not accept a connection \
             within {CONNECT_TIMEOUT:?}"
        )
    })?
    .map_err(|error| format!("control API on 127.0.0.1:{port} is unreachable: {error}"))?;
    tokio::time::timeout(WRITE_TIMEOUT, stream.write_all(request.as_bytes()))
        .await
        .map_err(|_| format!("failed to write control request within {WRITE_TIMEOUT:?}"))?
        .map_err(|error| format!("failed to write control request: {error}"))?;
    let mut raw = Vec::new();
    tokio::time::timeout(READ_TIMEOUT, stream.read_to_end(&mut raw))
        .await
        .map_err(|_| format!("control API did not answer within {READ_TIMEOUT:?}"))?
        .map_err(|error| format!("failed to read control response: {error}"))?;
    parse_response(&raw)
}

/// Split a raw HTTP/1.1 response into status code and JSON body. The server
/// answers with a content-length body and `Connection: close`, so the body
/// runs to the end of the stream.
fn parse_response(raw: &[u8]) -> Result<(u16, Value), String> {
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response (no header terminator)".to_string())?;
    let head = String::from_utf8_lossy(&raw[..header_end]);
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed HTTP status line: {head:?}"))?;
    let body = &raw[header_end + 4..];
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(body).map_err(|error| format!("malformed JSON body: {error}"))?
    };
    Ok((status, value))
}

#[cfg(test)]
mod tests {
    use super::parse_response;
    use serde_json::json;

    #[test]
    fn parses_status_and_json_body() {
        let body = json!({"ok": true, "data": {"status": "ok"}}).to_string();
        let raw = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let (status, value) = parse_response(raw.as_bytes()).expect("response parses");
        assert_eq!(status, 200);
        assert_eq!(value["ok"], true);
        assert_eq!(value["data"]["status"], "ok");
    }

    #[test]
    fn parses_error_envelopes_and_rejects_malformed_input() {
        let raw = b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 30\r\n\r\n\
                     {\"ok\":false,\"error\":\"no\"}";
        let (status, value) = parse_response(raw).expect("response parses");
        assert_eq!(status, 401);
        assert_eq!(value["ok"], false);

        assert!(parse_response(b"garbage").is_err());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\n\r\n{not json").is_err());
    }
}
