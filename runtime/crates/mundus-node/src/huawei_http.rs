//! Brokered Huawei Health cloud HTTP requests and direct dry-fact ingestion.
//!
//! Connector JS never sees `accessToken`, `refreshToken`, or `uid`: the host
//! pools one TLS client, refreshes the stored session, parses dry-fact streams
//! into `metric_days` and canonical objects, stitches `core.sleep` across page
//! boundaries, preserves user edits (`title`, `createdAt`), registers device
//! kinds, and handles `deleteInfos`.

use std::collections::BTreeSet;
use std::error::Error as StdError;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use domain::metrics::MAX_METRICS_APPEND_BATCH;
use flate2::read::GzDecoder;
use serde_json::{json, Value};

use crate::host::MundusCoreHost;
use crate::huawei_auth::{self, now_ms, VerifiedSession, DATA_ORIGINS, HEALTH_VERSION};
use crate::huawei_objects::deleted_object_ids;

mod ingest;

const MAX_PAGE_BYTES: usize = 32 * 1024 * 1024;
const INLINE_BODY_LIMIT_BYTES: usize = 512 * 1024;
const CONNECT_TIMEOUT_SECS: u64 = 20;
const READ_TIMEOUT_SECS: u64 = 60;
const DATA_TIMEOUT_SECS: u64 = 300;
const POOL_IDLE_TIMEOUT_SECS: u64 = 30;
const BUSY_RETRY_DELAYS_SECS: &[u64] = &[5, 15, 30];
const TRANSIENT_RETRY_DELAYS_SECS: &[u64] = &[2, 5, 15];

static DATA_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static AUTH_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

pub(crate) fn auth_http_client() -> Result<&'static reqwest::Client, String> {
    pooled_client(&AUTH_CLIENT, 30, None)
}

fn data_http_client() -> Result<&'static reqwest::Client, String> {
    pooled_client(&DATA_CLIENT, DATA_TIMEOUT_SECS, Some(READ_TIMEOUT_SECS))
}

fn pooled_client(
    slot: &'static OnceLock<reqwest::Client>,
    timeout_secs: u64,
    read_timeout_secs: Option<u64>,
) -> Result<&'static reqwest::Client, String> {
    if let Some(client) = slot.get() {
        return Ok(client);
    }
    let mut builder = engine_base::http::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .pool_idle_timeout(Duration::from_secs(POOL_IDLE_TIMEOUT_SECS))
        .timeout(Duration::from_secs(timeout_secs));
    if let Some(read_secs) = read_timeout_secs {
        builder = builder.read_timeout(Duration::from_secs(read_secs));
    }
    let built = builder
        .build()
        .map_err(|e| format!("http client: {}", format_error_chain(&e)))?;
    let _ = slot.set(built);
    slot.get()
        .ok_or_else(|| "http client init failed".to_string())
}

fn format_error_chain(err: &(dyn StdError + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(node) = current {
        let text = node.to_string();
        if !text.is_empty() && !parts.iter().any(|existing| existing == &text) {
            parts.push(text);
        }
        current = node.source();
    }
    parts.join(": ")
}

#[derive(Debug)]
enum BodyError {
    Fatal(String),
    Transient(String),
}

fn decode_response_body(
    raw: Vec<u8>,
    content_encoding: Option<&str>,
    path: &str,
) -> Result<Vec<u8>, BodyError> {
    let encodings: Vec<String> = content_encoding
        .unwrap_or("")
        .split(',')
        .map(|part| part.trim().to_ascii_lowercase())
        .filter(|part| !part.is_empty())
        .collect();
    if encodings.is_empty() || encodings.iter().all(|e| e == "identity") {
        return Ok(raw);
    }
    let [encoding] = encodings.as_slice() else {
        return Err(BodyError::Fatal(format!(
            "unsupported Content-Encoding {content_encoding:?} for dataQuery/{path}"
        )));
    };
    if encoding != "gzip" && encoding != "x-gzip" {
        return Err(BodyError::Fatal(format!(
            "unsupported Content-Encoding {content_encoding:?} for dataQuery/{path}"
        )));
    }
    let mut decoded = Vec::new();
    let limit = (MAX_PAGE_BYTES as u64).saturating_add(1);
    GzDecoder::new(raw.as_slice())
        .take(limit)
        .read_to_end(&mut decoded)
        .map_err(|e| BodyError::Transient(format!("decompress dataQuery/{path}: {e}")))?;
    if decoded.len() > MAX_PAGE_BYTES {
        return Err(BodyError::Fatal(format!(
            "Huawei dataQuery/{path} exceeded 32 MiB limit"
        )));
    }
    Ok(decoded)
}

fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504)
}

/// Dispatch one brokered `http.post` call from the `huawei-health` connector.
pub(crate) async fn post_data_query(
    data_dir: &Path,
    mundus_core: &Arc<MundusCoreHost>,
    params: Value,
) -> Result<Value, String> {
    let path = params
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| is_safe_query_path(p))
        .ok_or("http.post requires a safe relative dataQuery path")?;
    let extra = params
        .get("params")
        .and_then(Value::as_object)
        .ok_or("http.post requires a params JSON object")?;
    if extra.contains_key("token") {
        return Err("connector must not supply token; host injects it".into());
    }

    let session = huawei_auth::session_for_request(data_dir).await?;
    let raw = fetch_with_retry(&session, path, extra).await?;
    let parsed: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("Huawei response for {path} is not valid JSON: {e}"))?;

    if let Some(ingest_meta) = params.get("ingest").and_then(Value::as_object) {
        let stream = ingest_meta
            .get("stream")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("ingest.stream must be a non-empty string")?;
        if stream.ends_with("-versions") {
            return Ok(json!({
                "resultCode": parsed["resultCode"],
                "body": parsed,
                "size": raw.len(),
            }));
        }
        let result_code = parsed["resultCode"].as_i64().unwrap_or(-1);
        if result_code != 0 {
            return Ok(json!({
                "resultCode": parsed["resultCode"],
                "currentVersion": Value::Null,
                "count": 0,
                "metricsWritten": 0,
                "objectsWritten": 0,
                "size": raw.len(),
            }));
        }
        let page_summary = summarize_page(&parsed)?;
        let (metrics, candidate_objects, mut superseded_ids, record_count) =
            ingest::extract_stream_payload(mundus_core, stream, &parsed).await?;

        let metrics_written = metrics.len();
        let mut device_ids: BTreeSet<String> = BTreeSet::new();
        for m in &metrics {
            if !m.device_id.is_empty() {
                device_ids.insert(m.device_id.clone());
            }
        }
        for obj in &candidate_objects {
            if let Some(dev) = obj["props"]["deviceId"].as_str().filter(|s| !s.is_empty()) {
                device_ids.insert(dev.to_owned());
            }
        }
        for chunk in metrics.chunks(MAX_METRICS_APPEND_BATCH) {
            mundus_core
                .call("metrics.append", json!({ "samples": chunk }))
                .await?;
        }
        ingest::register_device_kinds(mundus_core, stream, &device_ids).await?;

        let objects_written =
            ingest::upsert_preserving_user_edits(mundus_core, &candidate_objects).await?;
        superseded_ids.extend(deleted_object_ids(stream, &parsed));
        ingest::delete_owned_objects(mundus_core, &superseded_ids).await?;

        let mut out = json!({
            "resultCode": parsed["resultCode"],
            "currentVersion": page_summary.current_version,
            "count": page_summary.count.max(record_count),
            "metricsWritten": metrics_written,
            "objectsWritten": objects_written,
            "size": raw.len(),
        });
        if raw.len() <= INLINE_BODY_LIMIT_BYTES {
            out["body"] = parsed;
        }
        return Ok(out);
    }

    if raw.len() > INLINE_BODY_LIMIT_BYTES {
        return Err(format!(
            "response for {path} is {} bytes; pass ingest metadata for large pages",
            raw.len()
        ));
    }
    Ok(json!({ "body": parsed, "size": raw.len() }))
}

fn is_safe_query_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains("..")
        && !path.contains('?')
        && !path.contains('#')
        && !path.contains("://")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-'))
}

async fn fetch_with_retry(
    session: &VerifiedSession,
    path: &str,
    extra: &serde_json::Map<String, Value>,
) -> Result<Vec<u8>, String> {
    if !DATA_ORIGINS.contains(&session.data_origin.as_str()) || session.site_id == 0 {
        return Err("unverified Huawei data origin".into());
    }
    let url = format!("https://{}/dataQuery/{path}", session.data_origin);
    let client = data_http_client()?;
    let mut body = json!({
        "token": session.access_token,
        "tokenType": 2,
        "source": 1,
        "appId": "com.huawei.health",
        "deviceId": "clientnull",
        "deviceType": "0",
        "upDeviceType": "0",
        "siteId": session.site_id.to_string(),
        "sysVersion": "Windows",
        "language": "en",
        "isManually": 1,
    });
    if let Some(map) = body.as_object_mut() {
        for (k, v) in extra {
            map.insert(k.clone(), v.clone());
        }
    }
    let transient_delays: Vec<Duration> = TRANSIENT_RETRY_DELAYS_SECS
        .iter()
        .copied()
        .map(Duration::from_secs)
        .collect();
    let busy_delays: Vec<Duration> = BUSY_RETRY_DELAYS_SECS
        .iter()
        .copied()
        .map(Duration::from_secs)
        .collect();
    fetch_url_with_retry(
        client,
        &url,
        path,
        &session.uid,
        &body,
        &transient_delays,
        &busy_delays,
    )
    .await
}

async fn read_body_bounded(
    response: &mut reqwest::Response,
    path: &str,
) -> Result<Vec<u8>, BodyError> {
    let mut raw = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if raw.len().saturating_add(chunk.len()) > MAX_PAGE_BYTES {
                    return Err(BodyError::Fatal(format!(
                        "Huawei dataQuery/{path} exceeded 32 MiB limit"
                    )));
                }
                raw.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(raw),
            Err(e) => {
                return Err(BodyError::Transient(format!(
                    "read dataQuery/{path}: {}",
                    format_error_chain(&e)
                )));
            }
        }
    }
}

async fn fetch_url_with_retry(
    client: &reqwest::Client,
    url: &str,
    path: &str,
    uid: &str,
    body_base: &Value,
    transient_delays: &[Duration],
    busy_delays: &[Duration],
) -> Result<Vec<u8>, String> {
    let mut transient_attempt = 0_usize;
    let mut busy_attempt = 0_usize;

    loop {
        let mut body = body_base.clone();
        if let Some(map) = body.as_object_mut() {
            map.insert("ts".to_owned(), json!(now_ms()));
        }
        let sent = client
            .post(url)
            .header(reqwest::header::ACCEPT_ENCODING, "gzip")
            .header("x-huid", uid)
            .header("x-version", HEALTH_VERSION)
            .json(&body)
            .send()
            .await;

        let mut response = match sent {
            Ok(resp) => resp,
            Err(e) => {
                let detail = format!(
                    "Huawei dataQuery/{path} request failed: {}",
                    format_error_chain(&e)
                );
                if let Some(&delay) = transient_delays.get(transient_attempt) {
                    tracing::warn!(
                        path,
                        attempt = transient_attempt + 1,
                        delay_secs = delay.as_secs(),
                        error = %detail,
                        "retrying Huawei dataQuery after transient error"
                    );
                    transient_attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(detail);
            }
        };

        let status = response.status();
        if !status.is_success() {
            let detail = format!("Huawei dataQuery/{path} returned HTTP {status}");
            if is_retryable_status(status) {
                if let Some(&delay) = transient_delays.get(transient_attempt) {
                    tracing::warn!(
                        path,
                        attempt = transient_attempt + 1,
                        delay_secs = delay.as_secs(),
                        error = %detail,
                        "retrying Huawei dataQuery after transient error"
                    );
                    transient_attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
            }
            return Err(detail);
        }

        let content_encoding = response
            .headers()
            .get(reqwest::header::CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let decoded = match read_body_bounded(&mut response, path)
            .await
            .and_then(|raw| decode_response_body(raw, content_encoding.as_deref(), path))
        {
            Ok(bytes) => bytes,
            Err(BodyError::Fatal(detail)) => return Err(detail),
            Err(BodyError::Transient(detail)) => {
                if let Some(&delay) = transient_delays.get(transient_attempt) {
                    tracing::warn!(
                        path,
                        attempt = transient_attempt + 1,
                        delay_secs = delay.as_secs(),
                        error = %detail,
                        "retrying Huawei dataQuery after transient error"
                    );
                    transient_attempt += 1;
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(detail);
            }
        };

        let busy = serde_json::from_slice::<Value>(&decoded)
            .ok()
            .and_then(|page| page["resultCode"].as_i64())
            == Some(1102);
        if !busy {
            return Ok(decoded);
        }
        if let Some(&delay) = busy_delays.get(busy_attempt) {
            busy_attempt += 1;
            tokio::time::sleep(delay).await;
            continue;
        }
        return Ok(decoded);
    }
}

struct PageSummary {
    current_version: Option<u64>,
    count: usize,
}

fn summarize_page(page: &Value) -> Result<PageSummary, String> {
    let mut count = 0_usize;
    let mut present = 0_usize;
    for field in ["data", "statisticTotal", "detailInfos"] {
        if let Some(value) = page.get(field) {
            present += 1;
            if field == "detailInfos" {
                count += value
                    .as_array()
                    .ok_or("detailInfos must be an array")?
                    .len();
            } else {
                for entries in value
                    .as_object()
                    .ok_or("page data map must be an object")?
                    .values()
                {
                    count += entries
                        .as_array()
                        .ok_or("page data entries must be an array")?
                        .len();
                }
            }
        }
    }
    if present > 1 {
        return Err("Huawei page contained multiple data payload keys".into());
    }
    if let Some(deleted) = page.get("deleteInfos") {
        count += deleted
            .as_array()
            .ok_or("deleteInfos must be an array")?
            .len();
    }
    let current_version = match page.get("currentVersion") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or("currentVersion must be u64")?),
    };
    Ok(PageSummary {
        current_version,
        count,
    })
}

#[cfg(test)]
#[path = "huawei_http_tests.rs"]
mod tests;
