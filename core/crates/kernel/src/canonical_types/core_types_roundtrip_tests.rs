use crate::service::MundusCoreService;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn core_types() -> Vec<(&'static str, Value)> {
    vec![
        (
            "core.task",
            json!({
                "state": {"kind":"open", "at":null},
                "planning": {"kind":"inbox", "period":"any", "date":null},
                "deadline": null,
                "reminders": [],
                "recurrence": null,
                "priority": "none",
                "checklist": [],
                "extensions": {}
            }),
        ),
        (
            "core.note",
            json!({"description":null, "kind":"note", "voice":null}),
        ),
        (
            "core.project",
            json!({
                "status": "active", "scheduledAt": null, "dueAt": null,
                "color": null, "extensions": {}
            }),
        ),
        ("core.tag", json!({"color":null, "extensions":{}})),
        (
            "core.person",
            json!({"firstName":null, "lastName":null, "patronymic":null, "birthDate":null}),
        ),
        (
            "core.image",
            json!({
                "fileName": null, "mimeType": null, "sizeBytes": null,
                "width": null, "height": null, "resolution": null,
                "altText": "", "extensions": {}
            }),
        ),
        (
            "core.time-entry",
            json!({
                "startedAt": "2026-10-24T12:00:00.000Z", "endedAt": null,
                "billable": false, "source": "manual", "taskTitle": null,
                "extensions": {}
            }),
        ),
        (
            "core.game",
            json!({
                "playStatus": null, "userRating": null, "genres": [],
                "platforms": [], "released": null, "description": null,
                "extensions": {}
            }),
        ),
        (
            "core.book",
            json!({
                "author": null, "isbn": null, "pageCount": null,
                "language": null, "publisher": null, "publishedDate": null,
                "sourceUrl": null, "extensions": {}
            }),
        ),
        (
            "core.file",
            json!({
                "fileName": "invoice.pdf", "mimeType": "application/pdf",
                "sizeBytes": 1024, "localPath": "/tmp/invoice.pdf", "category": "work"
            }),
        ),
        (
            "core.workout",
            json!({
                "activity": "strength", "startedAt": "2026-10-24T12:00:00.000Z",
                "durationSec": 2700, "distanceM": null, "avgHeartRate": null,
                "calories": null,
                "exercises": [{"name": "squat", "sets": [{"weightKg": 80.0, "reps": 5}]}],
                "source": "hevy", "sourceId": "hevy-1", "deviceId": null
            }),
        ),
        (
            "core.sleep",
            json!({
                "startedAt": "2026-12-24T22:00:00.000Z", "endedAt": "2026-12-25T05:30:00.000Z",
                "durationSec": 27000, "deepSec": 5400, "lightSec": 14400, "remSec": 6000,
                "awakeSec": 1200, "isNap": false, "source": "huawei-health",
                "sourceId": "huawei-health:sleep:1", "deviceId": "293816419"
            }),
        ),
        (
            "core.body-measurement",
            json!({
                "measuredAt": "2026-12-14T06:12:00.000Z", "weightKg": 98.15, "heightCm": 183.0,
                "heartRateBpm": 85, "method": "bia", "bodyFatPct": null, "muscleMassKg": null,
                "skeletalMuscleKg": null, "waterKg": null, "boneMassKg": null,
                "source": "huawei-health", "sourceId": "huawei-health:body:1",
                "deviceId": "217316360"
            }),
        ),
        (
            "core.blood-pressure",
            json!({
                "measuredAt": "2026-11-20T07:05:00.000Z", "systolicMmHg": 120,
                "diastolicMmHg": 78, "pulseBpm": 72, "source": "huawei-health",
                "sourceId": "huawei-health:bp:1", "deviceId": "181820492"
            }),
        ),
    ]
}

#[tokio::test]
async fn every_core_type_round_trips_through_upsert_get_and_list() {
    let dir = crate::test_support::temp_dir();
    let db_path = dir.path().join("ark.db");
    let service = MundusCoreService::open(db_path.to_string_lossy().into_owned())
        .await
        .expect("service opens with current core registrations");

    let result = async {
        for (index, (type_id, props)) in core_types().into_iter().enumerate() {
            let id = format!("core-type-{index}");
            let version = crate::canonical_types::definitions::current_canonical_version(type_id)
                .map_err(|error| format!("{type_id} registry failed: {error}"))?
                .ok_or_else(|| format!("{type_id} has no live version"))?;
            service
                .call(
                    "objects.upsert",
                    json!({
                        "object": {
                            "id": id.clone(),
                            "typeId": type_id,
                            "typeVersion": version,
                            "title": type_id,
                            "contentJson": {"type":"doc", "content":[{"type":"paragraph"}]},
                            "propsJson": props,
                            "createdAt": "2026-10-24T12:00:00.000Z",
                            "updatedAt": "2026-10-24T12:00:00.000Z",
                            "deletedAt": null
                        }
                    }),
                )
                .await
                .map_err(|error| format!("{type_id} upsert failed: {error}"))?;

            let stored = service
                .call("objects.get", json!({"id": id}))
                .await
                .map_err(|error| format!("{type_id} get failed: {error}"))?;
            if stored["typeId"] != type_id
                || stored["typeVersion"] != version.as_str()
                || stored["propsJson"] != props
            {
                return Err(format!(
                    "{type_id} get returned an unexpected object: {stored}"
                ));
            }

            let listed = service
                .call("objects.list", json!({"typeId": type_id}))
                .await
                .map_err(|error| format!("{type_id} list failed: {error}"))?;
            if listed.as_array().map(Vec::len) != Some(1)
                || listed[0]["id"] != id
                || listed[0]["typeId"] != type_id
            {
                return Err(format!(
                    "{type_id} list returned an unexpected result: {listed}"
                ));
            }
        }
        Ok::<(), String>(())
    }
    .await;

    service
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .expect("service shuts down before deleting the test database");
    result.expect("all core types round-trip through upsert, get, and list");
}
