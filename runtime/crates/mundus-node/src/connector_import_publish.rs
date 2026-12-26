//! Phase 2 and the atomic publish for streaming imports (variant B).
//!
//! After the entry's done window answers, the host — OUTSIDE the VM call,
//! so the 5 s VM timeout does not apply — reads the stage spool, groups the
//! per-row records by `identityKey` (file order within a group; interleaved
//! blocks of one identity merge into one group — the A,B,A case), and drives
//! the SAME persisted VM with group windows:
//!
//! ```text
//! main({group: {identityKey, rows: [payload...], done, groupIndex, groupCount}})
//! ```
//!
//! A window carries at most [`CONNECTOR_IMPORT_WINDOW_BYTES`] of serialized
//! rows; between the windows of ONE group the entry accumulates rows in VM
//! globals (bounded by the largest workout) and answers `{ok: true}` on
//! intermediate windows. The done window of a group answers
//! `{ok, decision, upsert?, item?}` with `decision` one of
//! `create|update|skip|conflict|failed`; the host validates the upsert
//! exactly like the single-write path ([`validated_workout_write`]) and
//! appends one line to the publish spool. After ALL groups the host
//! publishes the spool with ONE `objects.upsert.batch` call — all-or-nothing
//! in the kernel's caller-owned transaction. Any error in phase 1 or 2 fails
//! the finish fail-closed: no publish, every spool file deleted, published
//! zero.
//!
//! The kernel op `objects.upsert.batch` lands on the parallel kernel branch;
//! until the branches merge, tests inject a mock through [`BatchPublisher`].

use std::fs::OpenOptions;
use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use domain::sync_contracts::wire::{validate_import_id, CONNECTOR_IMPORT_WINDOW_BYTES};
use serde_json::{json, Value};

use crate::connector_import_vm::{call_vm, feed_window};
use crate::connector_writes::validated_workout_write;
use crate::host::MundusCoreHost;

use super::stage::group_records;
use super::{ImportSession, ImportSessionManager, SessionState};

/// The kernel batch write op this host publishes through. Implemented on the
/// parallel kernel branch (feat/u2-kernel-batch, PR #412); the contract
/// shape is params `{objects: [element...]}` -> data `{ok: true, applied: N}`,
/// where each element is field-for-field the single `objects.upsert` params
/// shape: `{"object": <envelope>, "expectedSnapshot"?, "operationId"?,
/// "device_id"?}`.
pub const BATCH_UPSERT_OPERATION: &str = "objects.upsert.batch";

/// The cap on items carried in the finish answer; `totalItems` always
/// reports the full count.
const FINISH_ITEMS_CAP: usize = 200;

/// The publish seam: one atomic batch write. Production wires
/// [`KernelBatchPublisher`] (a real `objects.upsert.batch` call); tests
/// inject a mock recording the params and answering per the contract.
pub trait BatchPublisher: Send + Sync {
    /// Publish every object in ONE atomic kernel call. `objects` are the
    /// wire elements of the batch params — each the single `objects.upsert`
    /// params shape `{"object": <envelope>}` (see
    /// [`BATCH_UPSERT_OPERATION`]).
    fn publish_batch<'a>(
        &'a self,
        host: &'a Arc<MundusCoreHost>,
        objects: Vec<Value>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;
}

/// The production publisher: a real `objects.upsert.batch` host call.
pub(crate) struct KernelBatchPublisher;

impl BatchPublisher for KernelBatchPublisher {
    fn publish_batch<'a>(
        &'a self,
        host: &'a Arc<MundusCoreHost>,
        objects: Vec<Value>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move {
            host.call(BATCH_UPSERT_OPERATION, json!({ "objects": objects }))
                .await
        })
    }
}

/// The phase-2 decision of one group, as the entry reports it on the
/// group's done window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Create,
    Update,
    Skip,
    Conflict,
    Failed,
}

impl Decision {
    fn as_str(self) -> &'static str {
        match self {
            Decision::Create => "create",
            Decision::Update => "update",
            Decision::Skip => "skip",
            Decision::Conflict => "conflict",
            Decision::Failed => "failed",
        }
    }

    /// The finish-answer counts key this decision aggregates into.
    fn count_key(self) -> &'static str {
        match self {
            Decision::Create => "created",
            Decision::Update => "updated",
            Decision::Skip => "skipped",
            Decision::Conflict => "conflicts",
            Decision::Failed => "failed",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "create" => Some(Decision::Create),
            "update" => Some(Decision::Update),
            "skip" => Some(Decision::Skip),
            "conflict" => Some(Decision::Conflict),
            "failed" => Some(Decision::Failed),
            _ => None,
        }
    }
}

/// One group's phase-2 outcome, parsed from the group's done-window answer.
struct GroupOutcome {
    identity_key: String,
    decision: Decision,
    upsert: Option<Value>,
    item: Option<Value>,
}

/// `connectors.import.finish`: the Unit-1 truncation gate, the done window,
/// then phase 2 + the atomic publish — or the legacy verbatim answer when
/// the entry never staged. Lives here (a child module of
/// [`super`]) to keep the session manager file under the size gate.
pub(super) async fn finish(
    manager: &ImportSessionManager,
    import_id: String,
) -> Result<Value, String> {
    validate_import_id(&import_id)?;
    manager.sweep_expired();
    let session = manager.session(&import_id)?;
    let _guard = session.op_lock.lock().await;
    let seq = {
        let meta = session.meta.lock().expect("meta lock");
        match meta.state {
            SessionState::Receiving => {}
            other => {
                return Err(format!(
                    "import session {import_id:?} is already {}",
                    other.as_str()
                ))
            }
        }
        if meta.received_bytes != session.total_bytes {
            // The Unit-1 gate: a finish whose received bytes do not equal
            // the declared totalBytes is a truncated transfer — refused
            // fail-closed (VM dropped, spools deleted, record removed), so
            // a partial file is never published as complete.
            let received = meta.received_bytes;
            let declared = session.total_bytes;
            drop(meta);
            manager.remove_session(&import_id, &session);
            return Err(format!(
                "import session {import_id:?} truncated: received {received} \
                 of {declared} declared bytes"
            ));
        }
        meta.next_seq
    };
    let done_result = match feed_window(&session, &import_id, seq, String::new(), true).await {
        Ok(value) => value,
        Err(message) => {
            manager.remove_session(&import_id, &session);
            return Err(message);
        }
    };
    if done_result.get("ok") == Some(&Value::Bool(false)) {
        // The entry reporting failure at done is a phase-1 error: fail
        // closed, exactly like a failed window feed.
        manager.remove_session(&import_id, &session);
        return Err(format!(
            "import session {import_id:?} entry reported failure at done"
        ));
    }
    let host = match manager.host.upgrade() {
        Some(host) => host,
        None => {
            manager.remove_session(&import_id, &session);
            return Err("node host is shut down".to_string());
        }
    };
    match finish_staged_import(manager, &import_id, &session, &host, done_result).await {
        Ok(answer) => {
            ImportSessionManager::cleanup_session(&session);
            let mut meta = session.meta.lock().expect("meta lock");
            meta.state = SessionState::Finished;
            meta.last_activity = Instant::now();
            Ok(answer)
        }
        Err(message) => {
            manager.remove_session(&import_id, &session);
            Err(message)
        }
    }
}

/// Phase 2 + publish after a successful done window. A session whose entry
/// never staged answers the done result VERBATIM (the legacy path); a staged
/// session is grouped, driven, and published atomically.
async fn finish_staged_import(
    manager: &ImportSessionManager,
    import_id: &str,
    session: &Arc<ImportSession>,
    host: &Arc<MundusCoreHost>,
    done_result: Value,
) -> Result<Value, String> {
    let records = session.stage_sink.read_records()?;
    if records.is_empty() {
        // Legacy entry: phase 2 and the batch publish are skipped and the
        // finish answer is the entry's done result exactly as before.
        return Ok(done_result);
    }
    let groups = group_records(records);
    let outcomes = drive_groups(session, import_id, &groups).await?;
    for (index, outcome) in outcomes.iter().enumerate() {
        let line = publish_line(index, outcome)?;
        append_publish_line(&session.publish_path, &line)?;
    }
    let lines = read_publish_spool(&session.publish_path)?;
    let envelopes: Vec<Value> = lines
        .iter()
        .filter_map(|line| {
            line.get("envelope")
                .filter(|value| !value.is_null())
                .cloned()
        })
        .collect();
    let mut applied = 0_u64;
    if !envelopes.is_empty() {
        // Each batch element is the single `objects.upsert` params shape:
        // the built envelope travels under the `object` key, exactly like
        // the single-write dispatch sends it.
        let objects: Vec<Value> = envelopes
            .into_iter()
            .map(|envelope| json!({ "object": envelope }))
            .collect();
        let expected = objects.len() as u64;
        let result = manager.batch_publisher.publish_batch(host, objects).await?;
        if result.get("ok") == Some(&Value::Bool(false)) {
            return Err(format!(
                "import session {import_id:?} batch publish refused: {result}"
            ));
        }
        applied = result
            .get("applied")
            .and_then(Value::as_u64)
            .unwrap_or(expected);
    }
    compose_finish_answer(done_result, &lines, applied)
}

/// Drive the persisted VM through every group, window by window, and collect
/// each group's done-window outcome.
async fn drive_groups(
    session: &Arc<ImportSession>,
    import_id: &str,
    groups: &[(String, Vec<Value>)],
) -> Result<Vec<GroupOutcome>, String> {
    let mut outcomes = Vec::with_capacity(groups.len());
    for (group_index, (identity_key, payloads)) in groups.iter().enumerate() {
        let windows = window_payloads(payloads);
        for (window_index, window) in windows.iter().enumerate() {
            let done = window_index + 1 == windows.len();
            let input = json!({
                "group": {
                    "identityKey": identity_key,
                    "rows": window,
                    "done": done,
                    "groupIndex": group_index,
                    "groupCount": groups.len(),
                }
            });
            let result = call_vm(session, import_id, input).await?;
            if done {
                let outcome = parse_group_outcome(identity_key, &result)
                    .map_err(|error| format!("group {group_index} ({identity_key:?}): {error}"))?;
                outcomes.push(outcome);
            }
            // Intermediate window bodies are ignored by contract ({ok:true}).
        }
        // Keep the session alive across a long phase 2: the TTL sweep must
        // not reap a session whose finish is still driving groups.
        session.meta.lock().expect("meta lock").last_activity = Instant::now();
    }
    Ok(outcomes)
}

/// Split a group's payloads into VM windows of at most
/// [`CONNECTOR_IMPORT_WINDOW_BYTES`] serialized bytes; a single oversized
/// payload travels alone.
fn window_payloads(payloads: &[Value]) -> Vec<Vec<Value>> {
    let mut windows: Vec<Vec<Value>> = Vec::new();
    let mut current: Vec<Value> = Vec::new();
    let mut current_bytes = 0_usize;
    for payload in payloads {
        let size = serde_json::to_string(payload)
            .expect("a JSON value serializes")
            .len();
        if !current.is_empty() && current_bytes + size > CONNECTOR_IMPORT_WINDOW_BYTES {
            windows.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current_bytes += size;
        current.push(payload.clone());
    }
    if !current.is_empty() {
        windows.push(current);
    }
    windows
}

/// Parse a group's done-window answer. Strict on purpose: an anomaly is a
/// phase-2 error and fails the whole finish (published zero), never a
/// silently mis-published import.
fn parse_group_outcome(identity_key: &str, result: &Value) -> Result<GroupOutcome, String> {
    let object = result
        .as_object()
        .ok_or_else(|| "group answer must be a JSON object".to_string())?;
    if object.get("ok") != Some(&Value::Bool(true)) {
        return Err("group answer must carry ok:true".to_string());
    }
    let decision = object
        .get("decision")
        .and_then(Value::as_str)
        .and_then(Decision::parse)
        .ok_or_else(|| "group answer carries an unknown decision".to_string())?;
    let upsert = object
        .get("upsert")
        .filter(|value| !value.is_null())
        .cloned();
    match decision {
        Decision::Create | Decision::Update if upsert.is_none() => {
            return Err(format!(
                "decision {:?} requires an upsert",
                decision.as_str()
            ))
        }
        Decision::Skip | Decision::Conflict | Decision::Failed if upsert.is_some() => {
            return Err(format!(
                "decision {:?} must not carry an upsert",
                decision.as_str()
            ))
        }
        _ => {}
    }
    let item = object.get("item").filter(|value| !value.is_null()).cloned();
    Ok(GroupOutcome {
        identity_key: identity_key.to_string(),
        decision,
        upsert,
        item,
    })
}

/// Validate one group outcome and build its publish-spool line: the kernel
/// envelope is built exactly like the single-write path (domain schema +
/// WRITABLE_TYPE_ID allowlist), so an invalid upsert fails the finish here,
/// naming the group.
fn publish_line(index: usize, outcome: &GroupOutcome) -> Result<Value, String> {
    let envelope = match &outcome.upsert {
        Some(upsert) => Some(
            validated_workout_write(upsert)
                .map_err(|error| format!("group {index} ({:?}): {error}", outcome.identity_key))?,
        ),
        None => None,
    };
    Ok(json!({
        "identityKey": outcome.identity_key,
        "decision": outcome.decision.as_str(),
        "envelope": envelope,
        "item": outcome.item,
    }))
}

/// Append one JSONL line to the session's publish spool.
fn append_publish_line(path: &Path, line: &Value) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("import publish spool open failed: {error}"))?;
    serde_json::to_writer(&mut file, line)
        .map_err(|error| format!("import publish spool write failed: {error}"))?;
    file.write_all(b"\n")
        .map_err(|error| format!("import publish spool write failed: {error}"))?;
    file.flush()
        .map_err(|error| format!("import publish spool flush failed: {error}"))
}

/// Read the publish spool back in append order.
fn read_publish_spool(path: &Path) -> Result<Vec<Value>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("import publish spool read failed: {error}"))?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .map_err(|error| format!("import publish spool line is not JSON: {error}"))
        })
        .collect()
}

/// Compose the finish answer: the entry's done-result keys (phase-1 counts)
/// plus the host-aggregated phase-2 decision counts, the spool items capped
/// at [`FINISH_ITEMS_CAP`] with the full `totalItems`, and `applied`.
fn compose_finish_answer(
    done_result: Value,
    lines: &[Value],
    applied: u64,
) -> Result<Value, String> {
    let mut answer = done_result
        .as_object()
        .cloned()
        .ok_or_else(|| "done result must be a JSON object".to_string())?;
    answer.insert("ok".to_string(), Value::Bool(true));
    let mut counts = answer
        .get("counts")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for line in lines {
        let key = line
            .get("decision")
            .and_then(Value::as_str)
            .and_then(Decision::parse)
            .map(Decision::count_key)
            .ok_or_else(|| "publish spool line carries an unknown decision".to_string())?;
        let entry = counts.entry(key.to_string()).or_insert_with(|| json!(0));
        let current = entry.as_u64().unwrap_or(0);
        *entry = json!(current + 1);
    }
    let items: Vec<Value> = lines
        .iter()
        .filter_map(|line| line.get("item").filter(|value| !value.is_null()).cloned())
        .collect();
    let total_items = items.len();
    answer.insert("counts".to_string(), Value::Object(counts));
    answer.insert(
        "items".to_string(),
        Value::Array(items.into_iter().take(FINISH_ITEMS_CAP).collect()),
    );
    answer.insert("totalItems".to_string(), json!(total_items));
    answer.insert("applied".to_string(), json!(applied));
    Ok(Value::Object(answer))
}
