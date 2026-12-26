use crate::am_codec::{actor_id_from_str, am_err, maybe_submap, read_str, submap};
use crate::contract::{
    AdapterRegistration, CanonicalPayload, ConflictSet, ContentMode, ContractError, CrdtMutation,
    CrdtTypeAdapter, DeletionModel, DocSchema, ReferenceDecl, ServiceFieldsDecl, SyncFamily,
    TransitionDecl,
};
use crate::object_ops::PAYLOAD_KEY;
use crate::service_layout::{
    check_service_version, default_service_fields_decl, ensure_service_root, init_service_area,
    write_deletion_intent, write_restore_deletion,
};
use crate::usage_hlc::{
    collect_usage_conflicts, project_usage_day_spans, put_hlc_field, read_deleted_at_from_service,
    read_hlc_winner, read_int_field, UsageDaySpanOp,
};
use automerge::transaction::Transactable;
use automerge::{AutoCommit, ObjType, ReadDoc, Value as AmValue, ROOT};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const USAGE_DAY_TYPE_ID: &str = "usage_day";
pub const USAGE_DAY_VERSION: &str = "1.0.0";

pub fn usage_day_doc_id(device_id: &str, day: &str) -> String {
    format!("usage-day:{device_id}:{day}")
}

pub fn parse_usage_day_doc_id(doc_id: &str) -> Option<(&str, &str)> {
    doc_id.strip_prefix("usage-day:")?.rsplit_once(':')
}

#[derive(Clone, Debug)]
pub struct UsageDayAdapter {
    registration: AdapterRegistration,
    schema: DocSchema,
}

impl Default for UsageDayAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl UsageDayAdapter {
    pub fn new() -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"usage_day:1.0.0:ad2");
        let schema_hash = format!("sha256:{:x}", hasher.finalize());
        Self {
            registration: AdapterRegistration {
                type_id: USAGE_DAY_TYPE_ID.to_string(),
                type_version: USAGE_DAY_VERSION.to_string(),
                schema_hash,
                adapter_version: 1,
                family: SyncFamily::Sequenced,
            },
            schema: DocSchema {
                envelope: vec![
                    "deviceId".into(),
                    "day".into(),
                    "originDeviceId".into(),
                    "originSeq".into(),
                    "hlc".into(),
                    "payload".into(),
                    "updatedAt".into(),
                ],
                excluded: Vec::new(),
                props: Vec::new(),
                content_mode: ContentMode::Atomic,
                references: Vec::new(),
            },
        }
    }

    /// Appends a batch of spans ONLY at the tail of the `spans` list (AD-2).
    /// Positional list inserts into the middle are forbidden.
    #[allow(clippy::too_many_arguments)]
    pub fn append_spans_batch(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        expected_device_id: Option<&str>,
        origin_seq: i64,
        hlc: &str,
        updated_at: &str,
        spans: &[UsageDaySpanOp],
    ) -> Result<Vec<u8>, ContractError> {
        let mut doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        doc.set_actor(actor_id_from_str(actor));
        check_service_version(&doc)?;
        let (_, root) = doc
            .get(&ROOT, PAYLOAD_KEY)
            .map_err(am_err)?
            .ok_or_else(|| ContractError::Automerge("missing payload root".into()))?;
        let device_id = read_str(&doc, &root, "deviceId")?.unwrap_or_default();
        if let Some(expected) = expected_device_id {
            if device_id != expected {
                return Err(ContractError::IdentityMismatch {
                    field: "deviceId".into(),
                    expected: expected.to_string(),
                    found: device_id,
                });
            }
        }

        let apps_id = submap(&mut doc, &root, "apps")?;
        let titles_id = submap(&mut doc, &root, "titles")?;
        let spans_id = match doc.get(&root, "spans").map_err(am_err)? {
            Some((AmValue::Object(ObjType::List), id)) => id,
            _ => doc
                .put_object(&root, "spans", ObjType::List)
                .map_err(am_err)?,
        };

        for span in spans {
            doc.put(&apps_id, span.app.as_str(), true).map_err(am_err)?;
            doc.put(&titles_id, span.title.as_str(), true)
                .map_err(am_err)?;
            let tail = doc.length(&spans_id);
            let item = doc
                .insert_object(&spans_id, tail, ObjType::Map)
                .map_err(am_err)?;
            doc.put(&item, "start", span.start).map_err(am_err)?;
            doc.put(&item, "dur", span.dur).map_err(am_err)?;
            doc.put(&item, "app", span.app.as_str()).map_err(am_err)?;
            doc.put(&item, "title", span.title.as_str())
                .map_err(am_err)?;
            doc.put(&item, "flags", span.flags).map_err(am_err)?;
            doc.put(&item, "hlc", span.hlc.as_str()).map_err(am_err)?;
        }

        let props = submap(&mut doc, &root, "props")?;
        put_hlc_field(&mut doc, &props, "originSeq", &json!(origin_seq), hlc)?;
        put_hlc_field(&mut doc, &props, "hlc", &json!(hlc), hlc)?;
        doc.put(&root, "originSeq", origin_seq).map_err(am_err)?;
        doc.put(&root, "hlc", hlc).map_err(am_err)?;
        doc.put(&root, "updatedAt", updated_at).map_err(am_err)?;
        Ok(doc.save())
    }

    pub fn set_compacted_through(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        compacted_through: &str,
    ) -> Result<Vec<u8>, ContractError> {
        let mut doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        doc.set_actor(actor_id_from_str(actor));
        let service = ensure_service_root(&mut doc)?;
        doc.put(&service, "compactedThrough", compacted_through)
            .map_err(am_err)?;
        Ok(doc.save())
    }

    pub fn read_compacted_through(doc_bytes: &[u8]) -> Result<Option<String>, ContractError> {
        let doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        let Some(service) = maybe_submap(&doc, &ROOT, crate::service_layout::SERVICE_NAMESPACE)
        else {
            return Ok(None);
        };
        read_str(&doc, &service, "compactedThrough")
    }
}

impl CrdtTypeAdapter for UsageDayAdapter {
    fn registration(&self) -> &AdapterRegistration {
        &self.registration
    }

    fn doc_schema(&self) -> &DocSchema {
        &self.schema
    }

    fn field_exclusions(&self) -> &[String] {
        &self.schema.excluded
    }

    fn deletion_model(&self) -> DeletionModel {
        DeletionModel::SoftDeleteAsData
    }

    fn service_fields(&self) -> ServiceFieldsDecl {
        default_service_fields_decl()
    }

    fn seed(&self, canonical: &CanonicalPayload, actor: &str) -> Result<Vec<u8>, ContractError> {
        if canonical.type_id != USAGE_DAY_TYPE_ID {
            return Err(ContractError::IdentityMismatch {
                field: "typeId".into(),
                expected: USAGE_DAY_TYPE_ID.into(),
                found: canonical.type_id.clone(),
            });
        }
        let mut doc = AutoCommit::new();
        doc.set_actor(actor_id_from_str(actor));
        let root = doc
            .put_object(&ROOT, PAYLOAD_KEY, ObjType::Map)
            .map_err(am_err)?;
        doc.put(&root, "id", canonical.id.as_str())
            .map_err(am_err)?;
        doc.put(&root, "typeId", USAGE_DAY_TYPE_ID)
            .map_err(am_err)?;
        doc.put(&root, "typeVersion", USAGE_DAY_VERSION)
            .map_err(am_err)?;
        doc.put(&root, "schemaHash", self.registration.schema_hash.as_str())
            .map_err(am_err)?;

        let props_obj = canonical.props_json.as_object();
        let (parsed_dev, parsed_day) = parse_usage_day_doc_id(&canonical.id).unwrap_or(("", ""));
        let device_id = props_obj
            .and_then(|m| m.get("deviceId"))
            .and_then(Value::as_str)
            .unwrap_or(parsed_dev);
        let day = props_obj
            .and_then(|m| m.get("day"))
            .and_then(Value::as_str)
            .unwrap_or(parsed_day);
        let origin_device_id = props_obj
            .and_then(|m| m.get("originDeviceId"))
            .and_then(Value::as_str)
            .unwrap_or(device_id);
        let origin_seq = props_obj
            .and_then(|m| m.get("originSeq"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let hlc = props_obj
            .and_then(|m| m.get("hlc"))
            .and_then(Value::as_str)
            .unwrap_or(canonical.updated_at.as_str());

        doc.put(&root, "deviceId", device_id).map_err(am_err)?;
        doc.put(&root, "day", day).map_err(am_err)?;
        doc.put(&root, "originDeviceId", origin_device_id)
            .map_err(am_err)?;
        doc.put(&root, "originSeq", origin_seq).map_err(am_err)?;
        doc.put(&root, "hlc", hlc).map_err(am_err)?;
        doc.put(&root, "createdAt", canonical.created_at.as_str())
            .map_err(am_err)?;
        doc.put(&root, "updatedAt", canonical.updated_at.as_str())
            .map_err(am_err)?;

        let props = doc
            .put_object(&root, "props", ObjType::Map)
            .map_err(am_err)?;
        put_hlc_field(&mut doc, &props, "originSeq", &json!(origin_seq), hlc)?;
        put_hlc_field(&mut doc, &props, "hlc", &json!(hlc), hlc)?;

        let apps_id = doc
            .put_object(&root, "apps", ObjType::Map)
            .map_err(am_err)?;
        let titles_id = doc
            .put_object(&root, "titles", ObjType::Map)
            .map_err(am_err)?;
        let spans_id = doc
            .put_object(&root, "spans", ObjType::List)
            .map_err(am_err)?;

        if let Some(day_payload) = props_obj
            .and_then(|m| m.get("payload"))
            .and_then(Value::as_object)
        {
            let a_arr = day_payload
                .get("a")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let t_arr = day_payload
                .get("t")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for app in &a_arr {
                if let Some(s) = app.as_str() {
                    doc.put(&apps_id, s, true).map_err(am_err)?;
                }
            }
            for title in &t_arr {
                if let Some(s) = title.as_str() {
                    doc.put(&titles_id, s, true).map_err(am_err)?;
                }
            }
            if let Some(s_arr) = day_payload.get("s").and_then(Value::as_array) {
                for entry in s_arr {
                    let Some(tuple) = entry.as_array() else {
                        continue;
                    };
                    if tuple.len() < 5 {
                        continue;
                    }
                    let start = tuple[0].as_i64().unwrap_or(0);
                    let dur = tuple[1].as_i64().unwrap_or(0);
                    let app_idx = tuple[2].as_u64().unwrap_or(0) as usize;
                    let title_idx = tuple[3].as_u64().unwrap_or(0) as usize;
                    let flags = tuple[4].as_i64().unwrap_or(0);
                    let app = a_arr.get(app_idx).and_then(Value::as_str).unwrap_or("");
                    let title = t_arr.get(title_idx).and_then(Value::as_str).unwrap_or("");
                    let tail = doc.length(&spans_id);
                    let item = doc
                        .insert_object(&spans_id, tail, ObjType::Map)
                        .map_err(am_err)?;
                    doc.put(&item, "start", start).map_err(am_err)?;
                    doc.put(&item, "dur", dur).map_err(am_err)?;
                    doc.put(&item, "app", app).map_err(am_err)?;
                    doc.put(&item, "title", title).map_err(am_err)?;
                    doc.put(&item, "flags", flags).map_err(am_err)?;
                    doc.put(&item, "hlc", hlc).map_err(am_err)?;
                }
            }
        }

        init_service_area(&mut doc, canonical.deleted_at.as_deref())?;
        Ok(doc.save())
    }

    fn validate_write(&self, _props: &Value) -> Result<(), ContractError> {
        Ok(())
    }

    fn apply_mutation(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        mutation: &CrdtMutation,
    ) -> Result<Vec<u8>, ContractError> {
        let mut doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        doc.set_actor(actor_id_from_str(actor));
        check_service_version(&doc)?;
        let (_, root) = doc
            .get(&ROOT, PAYLOAD_KEY)
            .map_err(am_err)?
            .ok_or_else(|| ContractError::Automerge("missing payload root".into()))?;
        match mutation {
            CrdtMutation::SetUsageProp { name, value, hlc } => {
                let props = submap(&mut doc, &root, "props")?;
                put_hlc_field(&mut doc, &props, name, value, hlc)?;
                doc.put(&root, "hlc", hlc.as_str()).map_err(am_err)?;
                doc.put(&root, "updatedAt", hlc.as_str()).map_err(am_err)?;
            }
            CrdtMutation::SetUpdatedAt(ts) => {
                doc.put(&root, "updatedAt", ts.as_str()).map_err(am_err)?;
            }
            CrdtMutation::SetDeletionIntent {
                state,
                deleted_at,
                actor: del_actor,
                at,
                reason,
            } => {
                write_deletion_intent(
                    &mut doc,
                    state,
                    deleted_at.as_deref(),
                    del_actor,
                    at,
                    reason,
                )?;
            }
            CrdtMutation::RestoreDeletion { restored_at } => {
                write_restore_deletion(&mut doc, restored_at)?;
            }
            other => {
                return Err(ContractError::InvalidMutation(format!(
                    "unsupported usage_day mutation: {other:?}"
                )));
            }
        }
        Ok(doc.save())
    }

    fn project(
        &self,
        doc_bytes: &[u8],
        object_id: &str,
    ) -> Result<CanonicalPayload, ContractError> {
        let doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        check_service_version(&doc)?;
        let (_, root) = doc
            .get(&ROOT, PAYLOAD_KEY)
            .map_err(am_err)?
            .ok_or_else(|| ContractError::Automerge("missing payload root".into()))?;
        let device_id = read_str(&doc, &root, "deviceId")?.unwrap_or_default();
        let day = read_str(&doc, &root, "day")?.unwrap_or_default();
        let origin_device_id = read_str(&doc, &root, "originDeviceId")?.unwrap_or_default();
        let mut origin_seq = read_int_field(&doc, &root, "originSeq")?;
        let mut hlc = read_str(&doc, &root, "hlc")?.unwrap_or_default();
        if let Some(props) = maybe_submap(&doc, &root, "props") {
            if let Some((v, _)) = read_hlc_winner(&doc, &props, "originSeq")? {
                origin_seq = v.as_i64().unwrap_or(origin_seq);
            }
            if let Some((v, _)) = read_hlc_winner(&doc, &props, "hlc")? {
                if let Some(s) = v.as_str() {
                    hlc = s.to_string();
                }
            }
        }

        let day_payload = project_usage_day_spans(&doc, &root)?;

        let created_at = read_str(&doc, &root, "createdAt")?.unwrap_or_default();
        let updated_at = read_str(&doc, &root, "updatedAt")?.unwrap_or_default();
        let deleted_at = read_deleted_at_from_service(&doc)?;

        let mut props_map = Map::new();
        props_map.insert("deviceId".into(), json!(device_id));
        props_map.insert("day".into(), json!(day));
        props_map.insert("originDeviceId".into(), json!(origin_device_id));
        props_map.insert("originSeq".into(), json!(origin_seq));
        props_map.insert("hlc".into(), json!(hlc));
        props_map.insert("payload".into(), day_payload);

        Ok(CanonicalPayload {
            id: object_id.to_string(),
            type_id: USAGE_DAY_TYPE_ID.to_string(),
            type_version: USAGE_DAY_VERSION.to_string(),
            title: format!("usage_day {device_id} {day}"),
            content_json: json!({}),
            props_json: Value::Object(props_map),
            links: BTreeMap::new(),
            created_at,
            updated_at,
            deleted_at,
        })
    }

    fn conflict_sets(&self, doc_bytes: &[u8]) -> Result<Vec<ConflictSet>, ContractError> {
        let doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        let Some((_, root)) = doc.get(&ROOT, PAYLOAD_KEY).map_err(am_err)? else {
            return Ok(Vec::new());
        };
        let Some(props) = maybe_submap(&doc, &root, "props") else {
            return Ok(Vec::new());
        };
        collect_usage_conflicts(&doc, &props)
    }

    fn references(&self) -> &[ReferenceDecl] {
        &self.schema.references
    }

    fn transitions(&self) -> &[TransitionDecl] {
        &[]
    }

    fn canonical_dump(&self, doc_bytes: &[u8], object_id: &str) -> Result<Value, ContractError> {
        let projected = self.project(doc_bytes, object_id)?;
        serde_json::to_value(projected).map_err(|e| ContractError::Serialization(e.to_string()))
    }
}
