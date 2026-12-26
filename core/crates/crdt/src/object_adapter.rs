use crate::am_codec::{actor_id_from_str, am_err, read_str};
use crate::conflict_scan::collect_conflict_sets;
use crate::contract::{
    AdapterRegistration, CanonicalPayload, ConflictSet, ContractError, CrdtMutation,
    CrdtTypeAdapter, DeletionModel, DocSchema, ReferenceDecl, ServiceFieldsDecl, SyncFamily,
    TransitionDecl,
};
use crate::object_ops::{apply_doc_mutation, project_doc, seed_doc, PAYLOAD_KEY};
use crate::schema_parse::{
    detect_content_mode, parse_prop_fields, parse_references, parse_sync_policy, resolve_alias,
    validate_props,
};
use crate::service_layout::{default_service_fields_decl, read_service_area};
use automerge::{AutoCommit, ObjId, ReadDoc, ROOT};
use domain::r#type::TypeRegistration;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct ObjectTypeAdapter {
    registration: AdapterRegistration,
    schema: DocSchema,
    field_exclusions: Vec<String>,
    transitions: Vec<TransitionDecl>,
    additional_properties: bool,
    required_props: Vec<String>,
}

impl ObjectTypeAdapter {
    /// Builds a generic object adapter from a runtime `TypeRegistration`
    /// (`object_types` row or built-in definition) after mandatory alias resolution.
    pub fn from_type_registration(
        reg: &TypeRegistration,
        alias_map: &BTreeMap<String, String>,
        transitions: Vec<TransitionDecl>,
    ) -> Result<Self, ContractError> {
        let canonical_type_id = resolve_alias(&reg.type_id, alias_map);
        let (envelope, mut excluded) =
            parse_sync_policy(&canonical_type_id, &reg.sync_policy_json)?;
        let parsed = parse_prop_fields(&reg.schema_json)?;
        let mut references = parse_references(&reg.relations_json)?;
        if canonical_type_id == "core.time-entry"
            && !references
                .iter()
                .any(|r| r.props_path.as_deref() == Some("props.taskId"))
        {
            references.push(ReferenceDecl {
                rel_type: "for-task".to_string(),
                target_type_id: "core.task".to_string(),
                min: Some(0),
                max: Some(1),
                props_path: Some("props.taskId".to_string()),
            });
        }
        let content_mode = detect_content_mode(&canonical_type_id, &reg.content_contract_json);

        let mut field_exclusions = Vec::new();
        if canonical_type_id == "core.file" {
            let local_path = "props.localPath".to_string();
            field_exclusions.push(local_path.clone());
            if !excluded.contains(&local_path) {
                excluded.push(local_path);
            }
        }

        let family = if reg.owner_kind == "legacy" || reg.version.contains("legacy") {
            SyncFamily::Legacy
        } else {
            SyncFamily::Object
        };

        Ok(Self {
            registration: AdapterRegistration {
                type_id: canonical_type_id,
                type_version: reg.version.clone(),
                schema_hash: reg.schema_hash.clone(),
                adapter_version: 1,
                family,
            },
            schema: DocSchema {
                envelope,
                excluded,
                props: parsed.props,
                content_mode,
                references,
            },
            field_exclusions,
            transitions,
            additional_properties: parsed.additional_properties,
            required_props: parsed.required,
        })
    }

    fn check_identity(&self, doc: &AutoCommit, root: &ObjId) -> Result<(), ContractError> {
        let check = |field: &str, expected: &str| -> Result<(), ContractError> {
            let found = read_str(doc, root, field)?.unwrap_or_default();
            if found != expected {
                return Err(ContractError::IdentityMismatch {
                    field: field.to_string(),
                    expected: expected.to_string(),
                    found,
                });
            }
            Ok(())
        };
        check("typeId", &self.registration.type_id)?;
        check("typeVersion", &self.registration.type_version)?;
        check("schemaHash", &self.registration.schema_hash)?;
        Ok(())
    }

    fn payload_root(&self, doc: &AutoCommit) -> Result<ObjId, ContractError> {
        let (_, id) = doc
            .get(&ROOT, PAYLOAD_KEY)
            .map_err(am_err)?
            .ok_or_else(|| ContractError::Automerge("missing payload root".into()))?;
        self.check_identity(doc, &id)?;
        Ok(id)
    }

    fn load_doc(&self, doc_bytes: &[u8], actor: Option<&str>) -> Result<AutoCommit, ContractError> {
        let mut doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        if let Some(a) = actor {
            doc.set_actor(actor_id_from_str(a));
        }
        Ok(doc)
    }
}

impl CrdtTypeAdapter for ObjectTypeAdapter {
    fn registration(&self) -> &AdapterRegistration {
        &self.registration
    }

    fn doc_schema(&self) -> &DocSchema {
        &self.schema
    }

    fn field_exclusions(&self) -> &[String] {
        &self.field_exclusions
    }

    fn deletion_model(&self) -> DeletionModel {
        DeletionModel::SoftDeleteAsData
    }

    fn service_fields(&self) -> ServiceFieldsDecl {
        default_service_fields_decl()
    }

    fn seed(&self, canonical: &CanonicalPayload, actor: &str) -> Result<Vec<u8>, ContractError> {
        if canonical.type_id != self.registration.type_id {
            return Err(ContractError::IdentityMismatch {
                field: "typeId".into(),
                expected: self.registration.type_id.clone(),
                found: canonical.type_id.clone(),
            });
        }
        let mut doc = AutoCommit::new();
        doc.set_actor(actor_id_from_str(actor));
        seed_doc(
            &mut doc,
            &self.registration,
            &self.schema,
            &self.field_exclusions,
            self.additional_properties,
            canonical,
        )?;
        doc.commit();
        Ok(doc.save())
    }

    fn validate_write(&self, props: &Value) -> Result<(), ContractError> {
        validate_props(
            props,
            &self.schema.props,
            &self.required_props,
            self.additional_properties,
        )
    }

    fn apply_mutation(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        mutation: &CrdtMutation,
    ) -> Result<Vec<u8>, ContractError> {
        let mut doc = self.load_doc(doc_bytes, Some(actor))?;
        let root = self.payload_root(&doc)?;
        apply_doc_mutation(
            &mut doc,
            &root,
            &self.schema,
            &self.field_exclusions,
            self.additional_properties,
            mutation,
        )?;
        doc.commit();
        Ok(doc.save())
    }

    fn project(
        &self,
        doc_bytes: &[u8],
        object_id: &str,
    ) -> Result<CanonicalPayload, ContractError> {
        let doc = self.load_doc(doc_bytes, None)?;
        let root = self.payload_root(&doc)?;
        project_doc(
            &doc,
            &root,
            &self.schema,
            object_id,
            &self.registration.type_id,
            &self.registration.type_version,
        )
    }

    fn conflict_sets(&self, doc_bytes: &[u8]) -> Result<Vec<ConflictSet>, ContractError> {
        let doc = self.load_doc(doc_bytes, None)?;
        let root = self.payload_root(&doc)?;
        collect_conflict_sets(&doc, &root, &self.schema, &self.field_exclusions)
    }

    fn references(&self) -> &[ReferenceDecl] {
        &self.schema.references
    }

    fn transitions(&self) -> &[TransitionDecl] {
        &self.transitions
    }

    fn canonical_dump(&self, doc_bytes: &[u8], object_id: &str) -> Result<Value, ContractError> {
        let obj = self.project(doc_bytes, object_id)?;
        let doc = self.load_doc(doc_bytes, None)?;
        let service = read_service_area(&doc)?;
        Ok(json!({
            "id": obj.id,
            "typeId": obj.type_id,
            "typeVersion": obj.type_version,
            "title": obj.title,
            "content": obj.content_json,
            "props": obj.props_json,
            "links": obj.links,
            "createdAt": obj.created_at,
            "updatedAt": obj.updated_at,
            "deletedAt": obj.deleted_at,
            "service": service,
        }))
    }
}
