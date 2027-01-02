use super::*;
use ::domain::metrics::{
    health_catalog, MetricQueryParams, MetricSampleInput, SourceDeviceUpsert,
    MAX_METRICS_APPEND_BATCH,
};

pub(super) async fn append_metrics(
    state: &Arc<ServiceState>,
    samples: Vec<MetricSampleInput>,
) -> Result<Value, String> {
    if samples.is_empty() {
        return Ok(json!({ "daysUpdated": 0, "samplesStored": 0 }));
    }
    let db = get_db_handle(state)?;
    let mut days_updated = 0_usize;
    let mut samples_stored = 0_usize;
    for chunk in samples.chunks(MAX_METRICS_APPEND_BATCH) {
        let out = db
            .submit_local_metric_append(db::CommandContext::engine(), chunk.to_vec())
            .await
            .map_err(|error| error.to_string())?;
        days_updated += out.days_updated;
        samples_stored += out.samples_stored;
    }
    Ok(json!({
        "daysUpdated": days_updated,
        "samplesStored": samples_stored,
    }))
}

pub(super) async fn query_metrics(
    state: &Arc<ServiceState>,
    params: MetricQueryParams,
) -> Result<Value, String> {
    get_db_handle(state)?
        .query_with_store(
            db::CommandContext::engine(),
            db::MetricReadQuery::Query(params),
        )
        .await
        .map_err(|error| error.to_string())
}

pub(super) async fn list_metric_series(
    state: &Arc<ServiceState>,
    source: Option<String>,
    device_id: Option<String>,
) -> Result<Value, String> {
    get_db_handle(state)?
        .query_with_store(
            db::CommandContext::engine(),
            db::MetricReadQuery::Series { source, device_id },
        )
        .await
        .map_err(|error| error.to_string())
}

pub(super) async fn metrics_catalog() -> Result<Value, String> {
    serde_json::to_value(health_catalog()).map_err(|error| error.to_string())
}

pub(super) async fn list_source_devices(
    state: &Arc<ServiceState>,
    source: Option<String>,
) -> Result<Value, String> {
    get_db_handle(state)?
        .query_with_store(
            db::CommandContext::engine(),
            db::MetricReadQuery::Devices { source },
        )
        .await
        .map_err(|error| error.to_string())
}

pub(super) async fn upsert_source_device(
    state: &Arc<ServiceState>,
    input: SourceDeviceUpsert,
) -> Result<Value, String> {
    let device = get_db_handle(state)?
        .submit_local_source_device_upsert(db::CommandContext::engine(), input)
        .await
        .map_err(|error| error.to_string())?;
    serde_json::to_value(device).map_err(|error| error.to_string())
}
