use crate::am_codec::{am_err, maybe_submap, read_str, read_value};
use crate::contract::{ConflictSet, ContractError};
use automerge::transaction::Transactable;
use automerge::{AutoCommit, ObjId, ObjType, ReadDoc, ScalarValue, Value as AmValue};
use domain::r#type::canonical_value;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const USAGE_PROJECTION_BATCH_SECS: i64 = 60;
pub const USAGE_MAX_WIRE_BATCH_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageDaySpanOp {
    pub start: i64,
    pub dur: i64,
    pub app: String,
    pub title: String,
    pub flags: i64,
    pub hlc: String,
}

/// 60-second projection batcher for `usage_day` AD-2.
/// Source events are persisted immediately by the caller; this batcher groups
/// spans into 60-second projection commits to stay within the <= 2s rebuild
/// and <= 1 MiB wire-batch SLO budgets.
#[derive(Clone, Debug)]
pub struct UsageProjectionBatcher {
    interval_secs: i64,
    window_start_unix: Option<i64>,
    pending: Vec<UsageDaySpanOp>,
}

impl Default for UsageProjectionBatcher {
    fn default() -> Self {
        Self::new(USAGE_PROJECTION_BATCH_SECS)
    }
}

impl UsageProjectionBatcher {
    pub fn new(interval_secs: i64) -> Self {
        Self {
            interval_secs: interval_secs.max(1),
            window_start_unix: None,
            pending: Vec::new(),
        }
    }

    pub fn record_source_span(&mut self, op: UsageDaySpanOp, now_unix_secs: i64) {
        if self.window_start_unix.is_none() {
            self.window_start_unix = Some(now_unix_secs);
        }
        self.pending.push(op);
    }

    pub fn should_flush(&self, now_unix_secs: i64) -> bool {
        match self.window_start_unix {
            Some(start) if !self.pending.is_empty() => now_unix_secs >= start + self.interval_secs,
            _ => false,
        }
    }

    pub fn drain_ready(&mut self, now_unix_secs: i64) -> Vec<UsageDaySpanOp> {
        if !self.should_flush(now_unix_secs) {
            return Vec::new();
        }
        self.window_start_unix = None;
        std::mem::take(&mut self.pending)
    }

    pub fn drain_all(&mut self) -> Vec<UsageDaySpanOp> {
        self.window_start_unix = None;
        std::mem::take(&mut self.pending)
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }
}

/// Writes a usage property wrapped with its HLC so concurrent updates from
/// different actors are preserved in `get_all` and resolved by max HLC rather
/// than Automerge's default `max(counter, actorId)`.
pub fn put_hlc_field(
    doc: &mut AutoCommit,
    props: &ObjId,
    key: &str,
    value: &Value,
    hlc: &str,
) -> Result<(), ContractError> {
    let cell = doc.put_object(props, key, ObjType::Map).map_err(am_err)?;
    doc.put(&cell, "hlc", hlc).map_err(am_err)?;
    match value {
        Value::Null => {
            doc.put(&cell, "v", ScalarValue::Null).map_err(am_err)?;
        }
        Value::Bool(b) => {
            doc.put(&cell, "v", *b).map_err(am_err)?;
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                doc.put(&cell, "v", i).map_err(am_err)?;
            } else if let Some(u) = n.as_u64() {
                doc.put(&cell, "v", u).map_err(am_err)?;
            } else if let Some(f) = n.as_f64() {
                doc.put(&cell, "v", f).map_err(am_err)?;
            }
        }
        Value::String(s) => {
            doc.put(&cell, "v", s.as_str()).map_err(am_err)?;
        }
        Value::Array(_) | Value::Object(_) => {
            let encoded = serde_json::to_string(value)
                .map_err(|e| ContractError::Serialization(e.to_string()))?;
            doc.put(&cell, "v", encoded).map_err(am_err)?;
            doc.put(&cell, "j", true).map_err(am_err)?;
        }
    }
    Ok(())
}

/// Resolves a usage property using `get_all` + **max HLC** (not `max(counter, actorId)`).
pub fn read_hlc_winner(
    doc: &AutoCommit,
    props: &ObjId,
    key: &str,
) -> Result<Option<(Value, Vec<Value>)>, ContractError> {
    let entries = doc.get_all(props, key).map_err(am_err)?;
    if entries.is_empty() {
        return Ok(None);
    }

    let mut candidates: Vec<(String, String, Value)> = Vec::with_capacity(entries.len());
    for (val, id) in entries {
        match val {
            AmValue::Object(ObjType::Map) => {
                let hlc = read_str(doc, &id, "hlc")?.unwrap_or_default();
                let is_json = matches!(
                    doc.get(&id, "j").map_err(am_err)?,
                    Some((AmValue::Scalar(s), _))
                        if matches!(s.as_ref(), ScalarValue::Boolean(true))
                );
                let raw_v = match doc.get(&id, "v").map_err(am_err)? {
                    Some((v2, id2)) => read_value(doc, &v2, &id2)?,
                    None => Value::Null,
                };
                let decoded = if is_json {
                    if let Some(s) = raw_v.as_str() {
                        serde_json::from_str(s)
                            .map_err(|e| ContractError::Serialization(e.to_string()))?
                    } else {
                        raw_v
                    }
                } else {
                    raw_v
                };
                let tie = canonical_value(&decoded).to_string();
                candidates.push((hlc, tie, decoded));
            }
            other => {
                let decoded = read_value(doc, &other, &id)?;
                let tie = canonical_value(&decoded).to_string();
                candidates.push((String::new(), tie, decoded));
            }
        }
    }

    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let variants: Vec<Value> = candidates.iter().map(|(_, _, v)| v.clone()).collect();
    let winner = candidates
        .pop()
        .map(|(_, _, v)| v)
        .unwrap_or_else(|| json!(null));
    Ok(Some((winner, variants)))
}

pub fn collect_usage_conflicts(
    doc: &AutoCommit,
    props: &ObjId,
) -> Result<Vec<ConflictSet>, ContractError> {
    let mut out = Vec::new();
    for key in doc.keys(props) {
        if let Some((_, variants)) = read_hlc_winner(doc, props, &key)? {
            if variants.len() > 1 {
                out.push(ConflictSet::new(format!("props.{key}"), variants)?);
            }
        }
    }
    Ok(out)
}

pub fn read_int_field(doc: &AutoCommit, parent: &ObjId, key: &str) -> Result<i64, ContractError> {
    match doc.get(parent, key).map_err(am_err)? {
        Some((AmValue::Scalar(s), _)) => match s.as_ref() {
            ScalarValue::Int(i) => Ok(*i),
            ScalarValue::Uint(u) => Ok(*u as i64),
            _ => Ok(0),
        },
        _ => Ok(0),
    }
}

pub fn read_deleted_at_from_service(doc: &AutoCommit) -> Result<Option<String>, ContractError> {
    let service = crate::service_layout::read_service_area(doc)?;
    let state = service
        .get("deletion")
        .and_then(|d| d.get("state"))
        .and_then(Value::as_str);
    if state == Some("delete_requested") {
        Ok(service
            .get("deletion")
            .and_then(|d| d.get("deletedAt"))
            .and_then(Value::as_str)
            .map(str::to_owned))
    } else {
        Ok(None)
    }
}

pub fn project_usage_day_spans(doc: &AutoCommit, root: &ObjId) -> Result<Value, ContractError> {
    let mut app_set = BTreeSet::new();
    let mut title_set = BTreeSet::new();
    if let Some(apps_id) = maybe_submap(doc, root, "apps") {
        for k in doc.keys(&apps_id) {
            app_set.insert(k);
        }
    }
    if let Some(titles_id) = maybe_submap(doc, root, "titles") {
        for k in doc.keys(&titles_id) {
            title_set.insert(k);
        }
    }
    let mut raw_spans = Vec::new();
    if let Some((AmValue::Object(ObjType::List), spans_id)) =
        doc.get(root, "spans").map_err(am_err)?
    {
        for i in 0..doc.length(&spans_id) {
            if let Some((AmValue::Object(ObjType::Map), item)) =
                doc.get(&spans_id, i).map_err(am_err)?
            {
                let app = read_str(doc, &item, "app")?.unwrap_or_default();
                let title = read_str(doc, &item, "title")?.unwrap_or_default();
                app_set.insert(app.clone());
                title_set.insert(title.clone());
                raw_spans.push((
                    read_int_field(doc, &item, "start")?,
                    read_int_field(doc, &item, "dur")?,
                    app,
                    title,
                    read_int_field(doc, &item, "flags")?,
                ));
            }
        }
    }
    let apps: Vec<String> = app_set.into_iter().collect();
    let titles: Vec<String> = title_set.into_iter().collect();
    let app_idx: BTreeMap<&str, usize> = apps
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let title_idx: BTreeMap<&str, usize> = titles
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let encoded_spans: Vec<Value> = raw_spans
        .into_iter()
        .map(|(start, dur, app, title, flags)| {
            let ai = app_idx.get(app.as_str()).copied().unwrap_or(0);
            let ti = title_idx.get(title.as_str()).copied().unwrap_or(0);
            json!([start, dur, ai, ti, flags])
        })
        .collect();
    Ok(json!({ "a": apps, "t": titles, "s": encoded_spans }))
}
