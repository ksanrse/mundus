//! E2E: the EXACTLY BUILT official connector packages install into an
//! empty profile, run in the isolated QuickJS VM against the real
//! in-process host, read back through the host, and converge on repeat
//! import.
//!
//! The packages come from the real build script
//! (`scripts/build-connectors.mjs`), run exactly as CI and the packagers
//! run it — no fixture, no hand-written manifest. This pins the whole
//! chain end to end: source `connectors/<id>/connector.json` → build
//! emission (`connector.json` + `entrySha256` + integrity) → the real
//! `ConnectorInstaller` → the QuickJS VM → the SDK allowlist and the
//! manifest `permissions[]` check → the validating write host
//! (`objects.upsert`, core.workout schema) → kernel `objects.upsert` →
//! `objects.list` read-back. The run input is the orchestrator-fixed
//! `{fileName, text, id?}` contract with non-empty synthetic data; a
//! repeat import of the same input must create no duplicates, and a
//! no-input run is the remote-activation health check (ready/status,
//! nothing imported).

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

/// Non-empty synthetic input per connector, matching each built entry's
/// documented minimal in-entry parse (the `{fileName, text, id?}`
/// contract). The `id` seed namespaces the deterministic object ids so a
/// repeat import converges.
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
            Some(json!({ "fileName": "workouts.csv", "text": csv, "id": "hevy-e2e-1" }))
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
                "id": "huawei-health-e2e-1",
            }))
        }
        _ => None,
    }
}

/// The saved object carries the entry's real parsed contents — proof the
/// write went through the validating host with the entry's own props.
fn assert_expected_contents(id: &str, object: &Value) -> Result<(), String> {
    let props = &object["propsJson"];
    assert_eq!(props["source"], json!(id));
    assert!(
        props["sourceId"]
            .as_str()
            .expect("sourceId string")
            .starts_with(&format!("{id}:")),
        "sourceId names the connector: {props}"
    );
    match id {
        "hevy" => {
            assert_eq!(object["title"], json!("Morning run"));
            assert_eq!(props["activity"], json!("strength"));
            assert_eq!(props["startedAt"], json!("2026-03-01T10:00:00.000Z"));
            assert_eq!(props["durationSec"], json!(1500));
            assert_eq!(props["exercises"][0]["name"], json!("Bench press"));
            assert_eq!(props["exercises"][0]["sets"][0]["weightKg"], json!(60));
            assert_eq!(props["exercises"][0]["sets"][1]["reps"], json!(8));
            assert_eq!(
                object["contentJson"]["hevy"]["fileName"],
                json!("workouts.csv")
            );
        }
        "huawei-health" => {
            assert_eq!(object["title"], json!("Run 2026-03-01"));
            assert_eq!(props["activity"], json!("run"));
            assert_eq!(props["startedAt"], json!("2026-03-01T10:00:00.000Z"));
            assert_eq!(props["durationSec"], json!(1500));
            assert_eq!(props["distanceM"], json!(5000));
            assert_eq!(props["calories"], json!(300));
            assert_eq!(
                object["contentJson"]["huaweiHealth"]["sport"]["name"],
                json!("Run")
            );
            assert_eq!(
                object["contentJson"]["huaweiHealth"]["workout"]["durationMs"],
                json!(1500000)
            );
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

            // 4. Run the built entry in its QuickJS VM with non-empty
            // {fileName, text, id?} input against the real host.
            let input = sample_input(id).expect("sample input for a known connector");
            let result = node
                .run_local(id, input.clone())
                .await
                .unwrap_or_else(|error| panic!("run {id}: {error}"));
            assert_eq!(result["ok"], json!(true), "run {id} result: {result}");
            assert_eq!(result["counts"]["create"], json!(1), "run {id}: {result}");
            assert_eq!(result["counts"]["failed"], json!(0), "run {id}: {result}");

            // 5. Read back through the host: one real core.workout object
            // with the entry's parsed contents, id namespaced by the seed.
            let saved = saved_objects(&host, id).await;
            assert_eq!(saved.len(), 1, "one saved object for {id}: {saved:?}");
            let object = &saved[0];
            assert_eq!(object["typeId"], json!("core.workout"));
            let seed = input["id"].as_str().expect("seed string");
            assert!(
                object["id"]
                    .as_str()
                    .expect("object id string")
                    .starts_with(&format!("{seed}-")),
                "object id is namespaced by the input seed: {object}"
            );
            assert_expected_contents(id, object)
                .expect("content expectations for a known connector");

            // 6. Repeat import with the SAME input converges: the entry
            // classifies the stored object as unchanged (skip) and no
            // duplicate is created.
            let repeat = node
                .run_local(id, input)
                .await
                .unwrap_or_else(|error| panic!("repeat run {id}: {error}"));
            assert_eq!(repeat["ok"], json!(true), "repeat {id}: {repeat}");
            assert_eq!(
                repeat["counts"]["create"],
                json!(0),
                "repeat {id}: {repeat}"
            );
            assert_eq!(repeat["counts"]["skip"], json!(1), "repeat {id}: {repeat}");
            assert_eq!(
                saved_objects(&host, id).await.len(),
                1,
                "repeat import of {id} creates no duplicates"
            );

            // 7. Remote-activation contract: NO input answers a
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
                "activation of {id} imports nothing"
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
