use super::*;

async fn object_read(state: &ServiceState, query: db::ObjectReadQuery) -> Result<Value, String> {
    get_db_handle(state)?
        .query_with_store(db::CommandContext::engine(), query)
        .await
        .map_err(|error| error.to_string())
}

/// `objects.list`. Supports ids, text search (optionally scoped by `typeId`),
/// pagination, and structured event-time/source/device/activity filters.
pub(super) async fn list(
    state: &Arc<ServiceState>,
    params: ::domain::object_read::ObjectsListParams,
) -> Result<Value, String> {
    if params.ids.is_some() && params.query.is_some() {
        return Err("objects.list accepts ids or query, not both".to_string());
    }
    if params.ids.is_some() && params.has_structured_filters() {
        return Err("objects.list cannot combine ids with structured filters".to_string());
    }
    let read = if let Some(ids) = params.ids {
        db::ObjectReadQuery::GetByIds(ids)
    } else if let Some(query) = params.query {
        if let Some(type_id) = params.type_id {
            db::ObjectReadQuery::SearchFiltered {
                query,
                type_id: Some(type_id),
            }
        } else {
            db::ObjectReadQuery::Search(query)
        }
    } else if params.has_structured_filters() {
        if params.summaries {
            db::ObjectReadQuery::ListSummariesFiltered(params)
        } else {
            db::ObjectReadQuery::ListFiltered(params)
        }
    } else {
        match params.type_id {
            Some(type_id) if params.summaries => db::ObjectReadQuery::ListSummariesByType {
                type_id,
                limit: params.limit,
                offset: params.offset,
            },
            Some(type_id) => db::ObjectReadQuery::ListByType {
                type_id,
                limit: params.limit,
                offset: params.offset,
            },
            None if params.summaries => db::ObjectReadQuery::ListSummaries {
                limit: params.limit,
                offset: params.offset,
            },
            None => db::ObjectReadQuery::List {
                limit: params.limit,
                offset: params.offset,
            },
        }
    };
    object_read(state, read).await
}

pub(super) async fn estimate_data_volume(
    state: &Arc<ServiceState>,
    scopes: Vec<crate::service::DataVolumeScope>,
) -> Result<Value, String> {
    let scopes = scopes
        .into_iter()
        .map(::store::data_volume::DataVolumeScope::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let query = ::store::data_volume::DataVolumeQuery::new(scopes)?;
    object_read(state, db::ObjectReadQuery::EstimateDataVolume(query)).await
}

pub(super) async fn list_running_time_entries(
    state: &Arc<ServiceState>,
    source: Option<String>,
) -> Result<Value, String> {
    object_read(state, db::ObjectReadQuery::ListRunningTime(source)).await
}

pub(super) async fn get_object(state: &Arc<ServiceState>, id: String) -> Result<Value, String> {
    object_read(state, db::ObjectReadQuery::Get(id)).await
}

pub(super) async fn get_object_write_snapshot(
    state: &Arc<ServiceState>,
    id: String,
) -> Result<Value, String> {
    object_read(state, db::ObjectReadQuery::WriteSnapshot(id)).await
}

pub(super) async fn task_merge_conflicts(
    state: &Arc<ServiceState>,
    object_id: String,
    unit: ::domain::task_merge::TaskMergeUnit,
) -> Result<Value, String> {
    let result = get_db_handle(state)?
        .query_with_store(
            db::CommandContext::engine(),
            db::TaskConflictSetQuery::new(object_id, unit),
        )
        .await
        .map_err(|error| error.to_string())?;
    serde_json::to_value(result).map_err(|error| error.to_string())
}

pub(super) async fn task_merge_append(
    state: &Arc<ServiceState>,
    operation: ::domain::task_merge::TaskMergeOperation,
    expected_conflict_digest: Option<String>,
) -> Result<Value, String> {
    let object_id = operation.object_id.clone();
    let result = get_db_handle(state)?
        .append_task_merge_operation(
            db::CommandContext::engine(),
            db::AppendTaskMergeOperationRequest::new(operation, expected_conflict_digest),
        )
        .await
        .map_err(|error| error.to_string())?;
    if !result.replayed {
        let runtime = state.sync.lock().await.clone();
        if let Some(runtime) = runtime {
            runtime.server.broadcast_task_merge_batches().await;
        }
        // The merge graph is task-only, so the type is known here.
        emit_event(crate::events::objects_changed(
            &object_id,
            Some("core.task"),
            "merge",
        ));
    }
    serde_json::to_value(result).map_err(|error| error.to_string())
}

pub(super) async fn upsert_object(
    state: &Arc<ServiceState>,
    object: MundusCoreObjectWrite,
    expected_snapshot: Option<ObjectWriteSnapshot>,
    operation_id: Option<String>,
    device_id: Option<String>,
) -> Result<Value, String> {
    let object_id = object.id.clone();
    let object_type_id = object.type_id.clone();
    let (entity, replayed) = if object.type_id == "core.task" {
        let command = db::LocalCoreTaskWrite::new(object, expected_snapshot, device_id);
        let result = get_db_handle(state)?
            .submit_local_core_task_write(db::CommandContext::engine(), operation_id, command)
            .await
            .map_err(|error| error.to_string())?;
        let replayed = result.replayed;
        let commit = result.value;
        let hlc = commit
            .receipt
            .resulting_hlc
            .ok_or_else(|| "object_write_receipt_missing_revision".to_string())?;
        (
            make_sync_entity(
                "object",
                &commit.object.id,
                serde_json::to_value(&commit.object).unwrap_or(json!({})),
                hlc,
                None,
            ),
            replayed,
        )
    } else {
        let result = get_db_handle(state)?
            .submit_local_object_upsert(
                db::CommandContext::engine(),
                ::store::object_mutation::LocalObjectUpsert {
                    object,
                    expected_snapshot,
                    device_id: local_write_device_id(device_id),
                },
                operation_id,
            )
            .await
            .map_err(|error| error.to_string())?;
        (result.value.entity, result.replayed)
    };
    if !replayed {
        maybe_broadcast_local_change(state, entity).await;
        emit_event(json!({
            "event": "object_upserted",
            "id": object_id,
            "type_id": object_type_id,
        }));
        emit_event(crate::events::objects_changed(
            &object_id,
            Some(&object_type_id),
            "upsert",
        ));
    }
    Ok(json!(true))
}

pub(super) async fn upsert_objects_batch(
    state: &Arc<ServiceState>,
    objects: Vec<MundusCoreObjectWrite>,
    device_id: Option<String>,
) -> Result<Value, String> {
    if objects.is_empty() {
        return Ok(json!(0));
    }
    let resolved_device = local_write_device_id(device_id);
    let mut meta = Vec::with_capacity(objects.len());
    let mut writes = Vec::with_capacity(objects.len());
    for object in objects {
        if object.type_id == "core.task" {
            return Err("objects.batch does not support core.task".into());
        }
        meta.push((object.id.clone(), object.type_id.clone()));
        writes.push(::store::object_mutation::LocalObjectUpsert {
            object,
            expected_snapshot: None,
            device_id: resolved_device.clone(),
        });
    }
    let commits = get_db_handle(state)?
        .submit_local_object_upsert_batch(db::CommandContext::engine(), writes)
        .await
        .map_err(|error| error.to_string())?;
    let count = commits.len();
    let entities = commits.into_iter().map(|c| c.entity).collect();
    maybe_broadcast_local_changes(state, entities).await;
    for (object_id, object_type_id) in meta {
        emit_event(json!({
            "event": "object_upserted",
            "id": object_id,
            "type_id": object_type_id,
        }));
        emit_event(crate::events::objects_changed(
            &object_id,
            Some(&object_type_id),
            "upsert",
        ));
    }
    Ok(json!(count))
}

pub(super) async fn delete_object(
    state: &Arc<ServiceState>,
    id: String,
    expected_snapshot: Option<ObjectWriteSnapshot>,
    operation_id: Option<String>,
    device_id: Option<String>,
) -> Result<Value, String> {
    let object_id = id.clone();
    let result = get_db_handle(state)?
        .submit_local_object_delete(
            db::CommandContext::engine(),
            crate::application::object_mutation::LocalObjectDelete {
                id,
                expected_snapshot,
                device_id: local_write_device_id(device_id),
            },
            operation_id,
        )
        .await
        .map_err(|error| error.to_string())?;
    if !result.replayed {
        let type_id = result.value.entity.data.get("typeId").cloned();
        maybe_broadcast_local_change(state, result.value.entity).await;
        emit_event(json!({
            "event": "object_deleted",
            "id": object_id,
        }));
        emit_event(crate::events::objects_changed(
            &object_id,
            type_id.as_ref().and_then(Value::as_str),
            "delete",
        ));
    }
    Ok(json!(true))
}
