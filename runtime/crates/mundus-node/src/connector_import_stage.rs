//! The phase-1 stage spool for streaming imports (variant B): per-row
//! records `{seq, identityKey, payload}` appended as JSONL by the session
//! VM's `mundus.import.stage` SDK calls, and read back host-side at finish
//! for the phase-2 grouping.
//!
//! The record shape is fixed with the entry zone: `seq` is the entry's own
//! row counter, `identityKey` groups rows into one workout (hevy:
//! title+startRaw; huawei: startTimeMs+sportType), and `payload` is opaque
//! to the host — it travels verbatim into the phase-2 group windows.
//! Staging is NOT a store write: the sync version does not move and nothing
//! is published until the atomic batch at finish.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

/// One staged per-row record, validated at the stage seam. `seq` is
/// validated but not kept: within-group file order is the append order.
#[derive(Clone, Debug)]
pub(crate) struct StagedRecord {
    pub(crate) identity_key: String,
    pub(crate) payload: Value,
}

/// The stage-spool file of one import session, shared by the session VM's
/// host bridge (appends, serialized by a lock) and the host-side phase 2
/// (reads at finish). The file is created lazily on the first append.
pub(crate) struct ImportStageSink {
    path: PathBuf,
    append_lock: Mutex<()>,
}

impl ImportStageSink {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            append_lock: Mutex::new(()),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Append one JSONL line per record; answers the number staged.
    pub(crate) fn append_records(&self, records: &[Value]) -> Result<usize, String> {
        if records.is_empty() {
            return Ok(0);
        }
        let _guard = self.append_lock.lock().expect("stage append lock");
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|error| format!("import stage spool open failed: {error}"))?;
        for record in records {
            serde_json::to_writer(&mut file, record)
                .map_err(|error| format!("import stage spool write failed: {error}"))?;
            file.write_all(b"\n")
                .map_err(|error| format!("import stage spool write failed: {error}"))?;
        }
        file.flush()
            .map_err(|error| format!("import stage spool flush failed: {error}"))?;
        Ok(records.len())
    }

    /// Read every staged record back in append (file) order. A missing file
    /// means the entry never staged — the legacy path.
    pub(crate) fn read_records(&self) -> Result<Vec<StagedRecord>, String> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("import stage spool read failed: {error}")),
        };
        let mut records = Vec::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let value: Value = serde_json::from_str(line).map_err(|error| {
                format!("import stage spool line {} is not JSON: {error}", index + 1)
            })?;
            records.push(
                validate_record(&value)
                    .map_err(|error| format!("import stage spool line {}: {error}", index + 1))?,
            );
        }
        Ok(records)
    }
}

/// Validate the `mundus.import.stage` payload: one record object or an
/// array of record objects. Records carry exactly the keys `seq`,
/// `identityKey`, `payload` — anything else is refused so integration typos
/// fail fast at the seam instead of silently landing in the spool.
pub(crate) fn records_from_params(params: &Value) -> Result<Vec<Value>, String> {
    let candidates: Vec<&Value> = match params {
        Value::Array(items) => items.iter().collect(),
        Value::Object(_) => vec![params],
        _ => {
            return Err(
                "import.stage payload must be a record object or an array of records".to_string(),
            )
        }
    };
    if candidates.is_empty() {
        return Err("import.stage payload lists no records".to_string());
    }
    let mut records = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        validate_record(candidate)?;
        records.push(candidate.clone());
    }
    Ok(records)
}

/// Validate one staged record against the fixed `{seq, identityKey,
/// payload}` shape.
fn validate_record(record: &Value) -> Result<StagedRecord, String> {
    let object = record
        .as_object()
        .ok_or_else(|| "staged record must be a JSON object".to_string())?;
    for key in object.keys() {
        if !matches!(key.as_str(), "seq" | "identityKey" | "payload") {
            return Err(format!("staged record has an unknown field {key:?}"));
        }
    }
    object
        .get("seq")
        .and_then(Value::as_u64)
        .ok_or_else(|| "staged record field \"seq\" must be a non-negative integer".to_string())?;
    let identity_key = object
        .get("identityKey")
        .and_then(Value::as_str)
        .filter(|key| !key.trim().is_empty())
        .ok_or_else(|| {
            "staged record field \"identityKey\" must be a non-empty string".to_string()
        })?;
    let payload = object
        .get("payload")
        .ok_or_else(|| "staged record field \"payload\" is required".to_string())?
        .clone();
    Ok(StagedRecord {
        identity_key: identity_key.to_string(),
        payload,
    })
}

/// Group staged records by `identityKey`: groups in first-appearance order,
/// payloads within a group in file order. Interleaved blocks of one identity
/// (the A,B,A case) merge into a SINGLE group keeping file order — no
/// contiguity is asserted.
pub(crate) fn group_records(records: Vec<StagedRecord>) -> Vec<(String, Vec<Value>)> {
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for record in records {
        match groups
            .iter_mut()
            .find(|(key, _)| *key == record.identity_key)
        {
            Some((_, payloads)) => payloads.push(record.payload),
            None => groups.push((record.identity_key, vec![record.payload])),
        }
    }
    groups
}
