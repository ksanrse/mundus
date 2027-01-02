//! E2E: the EXACTLY BUILT official connector packages install into an
//! empty profile, run in the isolated QuickJS VM against the real
//! in-process host, read back, and converge — under run-input contract
//! v2 (orchestrator-fixed): input is `{fileName, text}` ONLY (no `id`);
//! object ids derive only from the record's own identity digest
//! (`<connector>-workout-<digest16>`, never a caller seed); `fileName`
//! is metadata only (preserved in `contentJson.<connector>.fileName`) —
//! the same text under two fileNames must converge with zero new objects
//! (create=0, same id, count unchanged; skip or metadata-refresh update
//! both acceptable); repeat import skips; no-input run = activation
//! health check (ready/status, nothing imported).
//!
//! The packages come from the real build script
//! (`scripts/build-connectors.mjs`) exactly as CI and the packagers run
//! it — no fixture, no hand-written manifest — pinning the chain: source
//! manifest → build emission → real `ConnectorInstaller` → QuickJS VM →
//! SDK allowlist + manifest `permissions[]` → validating write host
//! (`objects.upsert`, core.workout schema) → kernel → `objects.list`
//! read-back.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mundus_connectors::ConnectorInstaller;
use mundus_node::connectors::NodeConnectorsRuntime;
use mundus_node::host::MundusCoreHost;
use serde_json::{json, Value};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// The full convergence counts shape both entries answer with.
fn counts(create: i64, update: i64, skip: i64) -> Value {
    json!({ "create": create, "update": update, "skip": skip, "conflict": 0, "failed": 0 })
}

/// Non-empty synthetic input per connector: `{fileName, text}` ONLY
/// (contract v2 — no `id` field), matching each built entry's documented
/// minimal in-entry parse.
fn sample_input(id: &str) -> Option<Value> {
    match id {
        "hevy" => {
            // Required columns title/start_time/end_time/exercise_title/
            // set_index plus metric weight_kg and reps; ISO-Z timestamps.
            let csv = concat!(
                "title,start_time,end_time,exercise_title,set_index,weight_kg,reps\n",
                "Morning run,2026-03-01T10:00:00Z,2026-03-01T10:25:00Z,Bench press,0,60,10\n",
                "Morning run,2026-03-01T10:00:00Z,2026-03-01T10:25:00Z,Bench press,1,60,8\n",
            );
            Some(json!({ "fileName": "workouts.csv", "text": csv }))
        }
        "huawei-health" => {
            // Flat export shape: sportType 4 = Run; startTime is epoch
            // milliseconds (2026-03-01T10:00:00Z); totalTime in ms.
            let export = concat!(
                "[{\"sportType\":4,\"startTime\":1772359200000,\"totalTime\":1500000,",
                "\"totalDistance\":5000,\"totalCalories\":300000,\"timeZone\":\"+03:00\"}]",
            );
            Some(json!({
                "fileName": "motion path detail data.json",
                "text": export,
            }))
        }
        _ => None,
    }
}

/// The same text under a different fileName — fileName is metadata only,
/// so this must converge onto the same objects.
fn renamed(input: &Value, file_name: &str) -> Value {
    let mut renamed = input.clone();
    renamed["fileName"] = json!(file_name);
    renamed
}

/// Contract v2 id shape `^<connector>-workout-[0-9a-f]+$`, shape-only:
/// huawei-health uses a 32-hex SHA-256 prefix aligned with Node CLI and cloud sync;
/// hevy uses a 16-hex digest.
fn assert_v2_object_id(id: &str, object: &Value) -> String {
    let prefix = format!("{id}-workout-");
    let object_id = object["id"].as_str().expect("object id string");
    let digest = object_id
        .strip_prefix(&prefix)
        .expect("object id carries the v2 identity-digest prefix");
    let expected_len = if id == "huawei-health" { 32 } else { 16 };
    assert_eq!(
        digest.len(),
        expected_len,
        "identity digest is {expected_len} hex chars: {object_id}"
    );
    assert!(
        digest
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "identity digest is lowercase hex: {object_id}"
    );
    object_id.to_string()
}

/// The saved object carries the entry's real parsed contents — proof the
/// write went through the validating host with the entry's own props,
/// with fileName preserved as content metadata.
fn assert_expected_contents(id: &str, object: &Value, file_name: &str) -> Result<(), String> {
    let props = &object["propsJson"];
    let content = &object["contentJson"];
    assert_eq!(props["source"], json!(id));
    let source_id = props["sourceId"].as_str().expect("sourceId string");
    assert!(
        source_id.starts_with(&format!("{id}:")),
        "sourceId names the connector: {props}"
    );
    match id {
        "hevy" => {
            let hevy = &content["hevy"];
            assert_eq!(object["title"], json!("Morning run"));
            assert_eq!(props["activity"], json!("strength"));
            assert_eq!(props["startedAt"], json!("2026-03-01T10:00:00.000Z"));
            assert_eq!(props["durationSec"], json!(1500));
            assert_eq!(props["exercises"][0]["name"], json!("Bench press"));
            assert_eq!(props["exercises"][0]["sets"][0]["weightKg"], json!(60));
            assert_eq!(props["exercises"][0]["sets"][1]["reps"], json!(8));
            assert_eq!(hevy["fileName"], json!(file_name));
        }
        "huawei-health" => {
            let huawei = &content["huaweiHealth"];
            assert_eq!(object["title"], json!("Run 2026-03-01"));
            assert_eq!(props["activity"], json!("run"));
            assert_eq!(props["startedAt"], json!("2026-03-01T10:00:00.000Z"));
            assert_eq!(props["durationSec"], json!(1500));
            assert_eq!(props["distanceM"], json!(5000));
            assert_eq!(props["calories"], json!(300));
            assert_eq!(huawei["sport"]["name"], json!("Run"));
            assert_eq!(huawei["workout"]["durationMs"], json!(1500000));
            assert_eq!(huawei["fileName"], json!(file_name));
        }
        other => return Err(format!("no content expectations for connector {other}")),
    }
    Ok(())
}

/// The saved objects for one connector source, from a host read-back.
async fn saved_objects(host: &MundusCoreHost, id: &str) -> Vec<Value> {
    let listed = host
        .call("objects.list", json!({ "typeId": "core.workout" }))
        .await
        .expect("list saved objects");
    listed
        .as_array()
        .expect("objects.list answers an array")
        .iter()
        .filter(|object| object["propsJson"]["source"] == json!(id))
        .cloned()
        .collect()
}

#[test]
fn built_official_packages_install_run_read_back_and_converge() {
    let temp = tempfile::tempdir().expect("tempdir");
    let out = temp.path().join("dist");

    // 1. The REAL build, exactly as CI and the packagers run it.
    let build = Command::new("node")
        .arg(repo_root().join("scripts").join("build-connectors.mjs"))
        .arg("--out")
        .arg(&out)
        .arg("--skip-tests")
        .current_dir(repo_root())
        .output()
        .expect("spawn node build");
    assert!(
        build.status.success(),
        "build failed: {}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        // 2. An EMPTY profile: fresh data dir + the real in-process host.
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        let db = data_dir.join("ark.db");
        let host = Arc::new(
            MundusCoreHost::open(&db.to_string_lossy())
                .await
                .expect("open host"),
        );
        let installer = ConnectorInstaller::new(&data_dir);
        let node = NodeConnectorsRuntime::new(&data_dir, &host);

        for id in ["hevy", "huawei-health"] {
            // 3. Install EXACTLY the built package — the real installer
            // verifies connector.json and the entry sha256.
            let installed = installer
                .install_or_existing(&out.join(id))
                .unwrap_or_else(|error| panic!("install {id}: {error}"));
            assert_eq!(installed.manifest.id, id);
            assert!(installed.manifest.permits("objects.list"));
            assert!(installed.manifest.permits("objects.upsert"));

            // 4. First run: non-empty {fileName, text} input (contract
            // v2 — no id field) through the VM against the real host.
            let input = sample_input(id).expect("sample input for a known connector");
            let file_name = input["fileName"].as_str().expect("fileName string");
            let result = node
                .run_local(id, input.clone())
                .await
                .unwrap_or_else(|error| panic!("run {id}: {error}"));
            assert_eq!(result["ok"], json!(true), "run {id} result: {result}");
            assert_eq!(result["counts"], counts(1, 0, 0), "run {id}: {result}");

            // 5. Read back through the host: one real core.workout object
            // with the v2 identity-digest id and the entry's parsed
            // contents, fileName preserved as metadata.
            let saved = saved_objects(&host, id).await;
            assert_eq!(saved.len(), 1, "one saved object for {id}: {saved:?}");
            let object = &saved[0];
            assert_eq!(object["typeId"], json!("core.workout"));
            let first_object_id = assert_v2_object_id(id, object);
            assert_expected_contents(id, object, file_name)
                .expect("content expectations for a known connector");

            // 6. Repeat import of the SAME file: all skip, no duplicates.
            let repeat = node
                .run_local(id, input.clone())
                .await
                .unwrap_or_else(|error| panic!("repeat run {id}: {error}"));
            assert_eq!(repeat["ok"], json!(true), "repeat {id}: {repeat}");
            assert_eq!(repeat["counts"], counts(0, 0, 1), "repeat {id}: {repeat}");
            assert_eq!(
                saved_objects(&host, id).await.len(),
                1,
                "repeat {id}: no duplicates"
            );

            // 7. Rename convergence (contract v2, orchestrator-refined):
            // the SAME text under a different fileName — fileName is
            // metadata only, so the second import creates nothing. A skip
            // or a metadata-refresh update are both acceptable; pinned:
            // create=0, the one record converges, same id, count unchanged.
            let renamed_result = node
                .run_local(id, renamed(&input, &format!("renamed-{file_name}")))
                .await
                .unwrap_or_else(|error| panic!("rename run {id}: {error}"));
            assert_eq!(
                renamed_result["ok"],
                json!(true),
                "rename {id}: {renamed_result}"
            );
            let renamed_counts = &renamed_result["counts"];
            for field in ["create", "conflict", "failed"] {
                assert_eq!(
                    renamed_counts[field],
                    json!(0),
                    "rename run {id} pins {field}=0: {renamed_result}"
                );
            }
            let converged = renamed_counts["skip"].as_i64().expect("skip count")
                + renamed_counts["update"].as_i64().expect("update count");
            assert_eq!(
                converged, 1,
                "rename run {id} converges the record: {renamed_result}"
            );
            let after_rename = saved_objects(&host, id).await;
            assert_eq!(after_rename.len(), 1, "rename of {id}: count unchanged");
            assert_eq!(
                after_rename[0]["id"],
                json!(first_object_id),
                "rename of {id} keeps the same object id"
            );

            // 8. Remote-activation contract: NO input answers a
            // ready/status response and imports nothing.
            let activation = node
                .run_local(id, Value::Null)
                .await
                .unwrap_or_else(|error| panic!("activation {id}: {error}"));
            assert_eq!(activation["status"], json!("ready"));
            assert_eq!(activation["connector"], json!(id));
            assert_eq!(
                saved_objects(&host, id).await.len(),
                1,
                "activation {id}: no import"
            );
        }

        let host = match Arc::try_unwrap(host) {
            Ok(host) => host,
            Err(_) => panic!("host still shared after the runs"),
        };
        host.shutdown(Instant::now() + Duration::from_secs(5))
            .await
            .expect("shutdown host");
    });
}
