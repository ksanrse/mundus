use super::super::*;
use super::{get_db_handle, local_write_device_id};
use crate::db::{CommandContext, CrdtConflictSetsQuery, CrdtEnrollCommand, CrdtMutateCommand};
use ::crdt::CrdtMutation;
use chrono::Utc;
use serde_json::{json, Value};
use std::sync::Arc;

async fn broadcast_am_outbound(state: &Arc<ServiceState>) {
    let runtime = state.sync.lock().await.clone();
    let Some(runtime) = runtime else {
        return;
    };
    runtime.server.broadcast_am_changes().await;
    let clients: Vec<_> = runtime.clients.lock().await.values().cloned().collect();
    for client in clients {
        client.broadcast_am_changes().await;
    }
    if let Some(relay) = runtime.relay.as_ref() {
        relay.broadcast_am_changes().await;
    }
}

pub(super) async fn crdt_enroll(
    state: &Arc<ServiceState>,
    object_id: String,
    type_id: Option<String>,
    device_id: Option<String>,
) -> Result<Value, String> {
    let local_device_id = local_write_device_id(device_id);
    let (resolved_type, enrolled) = get_db_handle(state)?
        .crdt_enroll_object(
            CommandContext::engine(),
            CrdtEnrollCommand {
                object_id: object_id.clone(),
                type_id,
                local_device_id,
            },
        )
        .await
        .map_err(|error| error.to_string())?;
    if enrolled {
        emit_event(crate::events::objects_changed(
            &object_id,
            Some(&resolved_type),
            "crdt.enroll",
        ));
        broadcast_am_outbound(state).await;
    }
    Ok(json!({
        "objectId": object_id,
        "typeId": resolved_type,
        "enrolled": enrolled,
    }))
}

pub(super) async fn crdt_put(
    state: &Arc<ServiceState>,
    object_id: String,
    type_id: Option<String>,
    mutation: CrdtMutation,
    device_id: Option<String>,
) -> Result<Value, String> {
    let local_device_id = local_write_device_id(device_id);
    let resolved_type = get_db_handle(state)?
        .crdt_mutate_object(
            CommandContext::engine(),
            CrdtMutateCommand {
                object_id: object_id.clone(),
                type_id,
                local_device_id,
                mutation,
                expected_conflict_digest: None,
            },
        )
        .await
        .map_err(|error| error.to_string())?;
    emit_event(crate::events::objects_changed(
        &object_id,
        Some(&resolved_type),
        "crdt.put",
    ));
    broadcast_am_outbound(state).await;
    Ok(json!({
        "objectId": object_id,
        "typeId": resolved_type,
        "applied": true,
    }))
}

pub(super) async fn crdt_conflicts(
    state: &Arc<ServiceState>,
    object_id: String,
    type_id: Option<String>,
) -> Result<Value, String> {
    let output = get_db_handle(state)?
        .query_with_store(
            CommandContext::engine(),
            CrdtConflictSetsQuery { object_id, type_id },
        )
        .await
        .map_err(|error| error.to_string())?;
    serde_json::to_value(output).map_err(|error| error.to_string())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn crdt_resolve(
    state: &Arc<ServiceState>,
    object_id: String,
    type_id: Option<String>,
    conflict_digest: String,
    resolution_id: String,
    intent_id: String,
    seen_variant_digests: Vec<String>,
    choice: String,
    expected_conflict_digest: Option<String>,
    device_id: Option<String>,
) -> Result<Value, String> {
    let local_device_id = local_write_device_id(device_id);
    let at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mutation = CrdtMutation::ResolveConflict {
        conflict_digest,
        resolution_id,
        intent_id,
        seen_variant_digests,
        choice,
        actor: local_device_id.clone(),
        at,
    };
    let resolved_type = get_db_handle(state)?
        .crdt_mutate_object(
            CommandContext::engine(),
            CrdtMutateCommand {
                object_id: object_id.clone(),
                type_id,
                local_device_id,
                mutation,
                expected_conflict_digest,
            },
        )
        .await
        .map_err(|error| error.to_string())?;
    emit_event(crate::events::objects_changed(
        &object_id,
        Some(&resolved_type),
        "crdt.resolve",
    ));
    broadcast_am_outbound(state).await;
    Ok(json!({
        "objectId": object_id,
        "typeId": resolved_type,
        "resolved": true,
    }))
}
