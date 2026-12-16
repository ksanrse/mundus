use super::*;

pub(super) async fn upsert_tracked_app(
    state: &Arc<ServiceState>,
    tracked_app: TrackedApp,
    device_id: Option<String>,
) -> Result<Value, String> {
    use ::store::tracked_app_mutation::{TrackedAppMutation, TrackedAppUpsert};

    let entity = get_db_handle(state)?
        .submit_tracked_app_mutation(
            db::CommandContext::engine(),
            TrackedAppMutation::Upsert(Box::new(TrackedAppUpsert {
                tracked_app,
                device_id: local_write_device_id(device_id),
            })),
        )
        .await
        .map_err(|error| error.to_string())?;
    maybe_broadcast_local_change(state, entity).await;
    Ok(json!(true))
}

pub(super) async fn delete_tracked_app(
    state: &Arc<ServiceState>,
    id: String,
    device_id: Option<String>,
) -> Result<Value, String> {
    use ::store::tracked_app_mutation::{TrackedAppDelete, TrackedAppMutation};

    let entity = get_db_handle(state)?
        .submit_tracked_app_mutation(
            db::CommandContext::engine(),
            TrackedAppMutation::Delete(TrackedAppDelete {
                id,
                device_id: local_write_device_id(device_id),
            }),
        )
        .await
        .map_err(|error| error.to_string())?;
    maybe_broadcast_local_change(state, entity).await;
    Ok(json!(true))
}

async fn submit_local_usage_write(
    state: &ServiceState,
    device_id: String,
    write: crate::application::usage::LocalUsageWrite,
) -> Result<Vec<SyncEntity>, String> {
    let mutations = get_db_handle(state)?
        .submit_local_usage_write(db::CommandContext::engine(), device_id, write)
        .await
        .map_err(|error| error.to_string())?;
    Ok(mutations
        .into_iter()
        .map(|mutation| {
            make_sync_entity(
                mutation.entity_type,
                &mutation.id,
                mutation.data,
                mutation.hlc,
                mutation.deleted,
            )
        })
        .collect())
}

pub(super) async fn upsert_usage_session(
    state: &Arc<ServiceState>,
    usage_session: UsageSession,
    device_id: Option<String>,
) -> Result<Value, String> {
    let entities = submit_local_usage_write(
        state,
        local_write_device_id(device_id),
        crate::application::usage::LocalUsageWrite::UpsertSession(usage_session),
    )
    .await?;
    maybe_broadcast_local_changes(state, entities).await;
    Ok(json!(true))
}

pub(super) async fn delete_usage_session(
    state: &Arc<ServiceState>,
    id: String,
    device_id: Option<String>,
) -> Result<Value, String> {
    let entities = submit_local_usage_write(
        state,
        local_write_device_id(device_id),
        crate::application::usage::LocalUsageWrite::DeleteSession(id),
    )
    .await?;
    maybe_broadcast_local_changes(state, entities).await;
    Ok(json!(true))
}

pub(super) async fn upsert_usage_event(
    state: &Arc<ServiceState>,
    usage_event: UsageEvent,
    device_id: Option<String>,
) -> Result<Value, String> {
    let entities = submit_local_usage_write(
        state,
        local_write_device_id(device_id),
        crate::application::usage::LocalUsageWrite::UpsertEvent(usage_event),
    )
    .await?;
    maybe_broadcast_local_changes(state, entities).await;
    Ok(json!(true))
}

pub(super) async fn delete_usage_event(
    state: &Arc<ServiceState>,
    id: String,
    device_id: Option<String>,
) -> Result<Value, String> {
    let entities = submit_local_usage_write(
        state,
        local_write_device_id(device_id),
        crate::application::usage::LocalUsageWrite::DeleteEvent(id),
    )
    .await?;
    maybe_broadcast_local_changes(state, entities).await;
    Ok(json!(true))
}

pub(super) async fn upsert_usage_span(
    state: &Arc<ServiceState>,
    usage_span: UsageSpanWrite,
) -> Result<Value, String> {
    let entities = submit_local_usage_write(
        state,
        usage_span.device_id.clone(),
        crate::application::usage::LocalUsageWrite::UpsertSpan(usage_span),
    )
    .await?;
    let ids = entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect::<Vec<_>>();
    maybe_broadcast_local_changes(state, entities).await;
    Ok(json!({ "usageDayIds": ids }))
}

/// One batch of spans, one transaction. Answers the day ids it touched, like
/// the single-span write, but with one revision per day rather than per span.
pub(super) async fn upsert_usage_spans_batch(
    state: &Arc<ServiceState>,
    usage_spans: Vec<UsageSpanWrite>,
) -> Result<Value, String> {
    if usage_spans.is_empty() {
        return Ok(json!({ "usageDayIds": [] }));
    }
    let device_id = usage_spans[0].device_id.clone();
    let entities = submit_local_usage_write(
        state,
        device_id,
        crate::application::usage::LocalUsageWrite::UpsertSpans(usage_spans),
    )
    .await?;
    let ids = entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect::<Vec<_>>();
    maybe_broadcast_local_changes(state, entities).await;
    Ok(json!({ "usageDayIds": ids }))
}

/// Один батч компакции журнала usage-синка (правило — в
/// `::store::usage_sync_log`). Возвращает `has_more`, чтобы Engine loop
/// знал, когда остановиться.
pub(super) async fn compact_usage_sync_log(
    state: &Arc<ServiceState>,
    older_than_days: Option<i64>,
    batch_limit: Option<i64>,
    device_id: Option<String>,
) -> Result<Value, String> {
    let days = older_than_days
        .filter(|days| *days > 0)
        .unwrap_or(::store::usage_sync_log::USAGE_SYNC_LOG_RETENTION_DAYS);
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(days))
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string();
    let limit = batch_limit.unwrap_or(2_000).clamp(1, 50_000);
    let deleted = get_db_handle(state)?
        .compact_usage_sync_log(
            db::CommandContext::engine_maintenance(),
            db::CompactUsageSyncLogCommand::new(device_id, cutoff, limit),
        )
        .await
        .map_err(|error| error.to_string())?;
    Ok(json!({
        "deleted": deleted,
        "has_more": deleted as i64 == limit,
    }))
}

pub(super) async fn get_usage_title_total(
    state: &Arc<ServiceState>,
    query: String,
) -> Result<Value, String> {
    usage_read(state, db::UsageReadQuery::TitleTotal(query)).await
}

pub(super) async fn list_recent_usage_processes(
    state: &Arc<ServiceState>,
    limit: Option<i64>,
) -> Result<Value, String> {
    usage_read(
        state,
        db::UsageReadQuery::RecentProcesses(limit.unwrap_or(10)),
    )
    .await
}

pub(super) async fn search_usage_processes(
    state: &Arc<ServiceState>,
    query: String,
    limit: Option<i64>,
) -> Result<Value, String> {
    usage_read(
        state,
        db::UsageReadQuery::SearchProcesses {
            query,
            limit: limit.unwrap_or(10),
        },
    )
    .await
}

pub(super) async fn get_usage_summary(
    state: &Arc<ServiceState>,
    bindings: Vec<UsageTimeBinding>,
    range_start: Option<String>,
    range_end: Option<String>,
) -> Result<Value, String> {
    usage_read(
        state,
        db::UsageReadQuery::GamePlaytimeSummary {
            bindings,
            range_start,
            range_end,
        },
    )
    .await
}

pub(super) async fn get_usage_timeline(
    state: &Arc<ServiceState>,
    day: String,
    device_id: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
    include_titles: bool,
) -> Result<Value, String> {
    usage_read(
        state,
        db::UsageReadQuery::Timeline {
            day,
            device_id,
            offset: offset.unwrap_or(0),
            limit: limit.unwrap_or(::store::usage_queries::DEFAULT_USAGE_TIMELINE_LIMIT),
            include_titles,
        },
    )
    .await
}

pub(super) async fn get_usage_timeline_range(
    state: &Arc<ServiceState>,
    from_day: String,
    to_day: String,
    device_id: Option<String>,
    include_titles: bool,
) -> Result<Value, String> {
    let days = usage_read(
        state,
        db::UsageReadQuery::TimelineRange {
            from_day,
            to_day,
            device_id,
            include_titles,
        },
    )
    .await?;
    // Named, not a bare array: a caller reads `days` and knows what it got.
    Ok(json!({ "days": days }))
}

pub(super) async fn usage_read(
    state: &ServiceState,
    query: db::UsageReadQuery,
) -> Result<Value, String> {
    get_db_handle(state)?
        .query_with_store(db::CommandContext::engine(), query)
        .await
        .map_err(|error| error.to_string())
}

pub(super) async fn get_usage_app_labels(
    state: &Arc<ServiceState>,
    app_ids: Vec<String>,
) -> Result<Value, String> {
    if app_ids.len() > 1000 {
        return Err("usage.apps.labels accepts at most 1000 ids".to_owned());
    }
    usage_read(state, db::UsageReadQuery::AppLabels(app_ids)).await
}
