//! Seeding for the `usage.analytics` window tests: a temp-database service,
//! tracked apps, and the compact spans every read is derived from.

use super::*;
use serde_json::Value;

/// 2026-05-04T00:00:00Z, the UTC midnight every seeded span hangs off.
pub(super) const MIDNIGHT: i64 = 1_777_852_800;
pub(super) const MS_PER_SECOND: i64 = 1_000;
pub(super) const MS_PER_DAY: i64 = 86_400_000;
pub(super) const DEVICE: &str = "range-device";

pub(super) async fn open_service() -> (ServiceFixture, MundusCoreService) {
    let fixture = service_fixture();
    let db_path = fixture.db_path().to_string_lossy().into_owned();
    initialize_test_database(&fixture.state, db_path.clone())
        .await
        .unwrap();
    let service = MundusCoreService::open(&db_path)
        .await
        .expect("the service opens the database");
    (fixture, service)
}

pub(super) async fn close(fixture: ServiceFixture, service: MundusCoreService) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    service.shutdown(deadline).await.unwrap();
    fixture.shutdown().await;
}

pub(super) async fn record_app(service: &MundusCoreService, id: &str, display_name: &str) {
    service
        .call(
            "usage.apps.upsert",
            json!({ "tracked_app": {
                "id": id,
                "platform": "windows",
                "exePath": format!("C:/Apps/{id}/{id}.exe"),
                "normalizedExePath": format!(r"c:\apps\{id}\{id}.exe"),
                "processName": format!("{id}.exe"),
                "displayName": display_name,
                "publisher": Value::Null,
                "iconRef": Value::Null,
                "firstSeenAt": "2026-01-01T00:00:00.000Z",
                "lastSeenAt": "2026-01-01T00:00:00.000Z",
            }}),
        )
        .await
        .expect("the tracked app write is accepted");
}

pub(super) async fn record_span(
    service: &MundusCoreService,
    start: i64,
    end: i64,
    app_id: &str,
    window_title: Option<&str>,
    flags: i64,
) {
    service
        .call(
            "usage.spans.upsert",
            json!({ "usage_span": {
                "deviceId": DEVICE,
                "startedAtUnix": start,
                "endedAtUnix": end,
                "trackedAppId": app_id,
                "windowTitle": window_title,
                "flags": flags,
                "updatedAt": "2026-05-04T00:00:00.000Z",
            }}),
        )
        .await
        .expect("the span write is accepted");
}

pub(super) async fn analytics(
    service: &MundusCoreService,
    operation: &str,
    params: Value,
) -> Value {
    service
        .call(operation, params)
        .await
        .expect("the analytics read accepts the window")
}

pub(super) fn without_generated_at(mut snapshot: Value) -> Value {
    if let Some(object) = snapshot.as_object_mut() {
        object.remove("generatedAt");
    }
    snapshot
}

/// One number of one ranked app, `None` when the report leaves that app out.
pub(super) fn app_field(snapshot: &Value, app_id: &str, field: &str) -> Option<i64> {
    snapshot["topApps"]
        .as_array()?
        .iter()
        .find(|row| row["id"] == json!(app_id))
        .and_then(|row| row[field].as_i64())
}
