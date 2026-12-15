//! Connector credentials, kept next to the database: `<data-dir>/connectors/<id>.json`.
//!
//! A connector's API key (Hevy's, a scraping session's) is written by the
//! Manager's «Подключить» dialog through the `connectors.auth.set` operation
//! and read back only as a yes/no — the key itself never leaves the machine and
//! never reaches the UI. The file is created 0600, like `device-key.txt`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// One connector id is a file name: letters, digits, `-`, `_`, `.` only, so an
/// id can never escape the `connectors/` directory.
fn safe_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(format!("недопустимый id коннектора: {id:?}"))
    }
}

fn file_for(data_dir: &Path, id: &str) -> Result<PathBuf, String> {
    safe_id(id)?;
    Ok(data_dir.join("connectors").join(format!("{id}.json")))
}

/// `connectors.auth.set { id, key }`: stores the key, `null`/`""` clears it.
pub fn set(data_dir: &Path, params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).unwrap_or("");
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let file = file_for(data_dir, id)?;
    fs::create_dir_all(file.parent().ok_or("no connectors dir")?)
        .map_err(|e| format!("connectors dir: {e}"))?;
    if key.is_empty() {
        let _ = fs::remove_file(&file);
        return Ok(json!({ "connected": false }));
    }
    let body = json!({ "id": id, "key": key });
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&file)
            .and_then(|mut f| {
                use std::io::Write;
                f.write_all(body.to_string().as_bytes())
            })
            .map_err(|e| format!("write {}: {e}", file.display()))?;
    }
    #[cfg(not(unix))]
    {
        fs::write(&file, body.to_string()).map_err(|e| format!("write {}: {e}", file.display()))?;
    }
    Ok(json!({ "connected": true }))
}

/// `connectors.auth.check { id, key, nonce }`: asks the service whether the key
/// is valid, without storing it. The answer carries the `nonce` back, so a slow
/// answer to an old key is never mistaken for the key being typed now; the key
/// itself never comes back.
pub async fn check(params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).unwrap_or("");
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let nonce = params.get("nonce").cloned().unwrap_or(Value::Null);
    let ok = match id {
        "hevy" => hevy_key_valid(key).await,
        other => return Err(format!("no verifier for connector {other:?}")),
    };
    Ok(json!({ "id": id, "ok": ok, "nonce": nonce }))
}

/// One cheap Hevy call with the key: any 2xx means it is accepted.
async fn hevy_key_valid(key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    let Ok(client) = engine_base::http::client_builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
    else {
        return false;
    };
    match client
        .get("https://api.hevyapp.com/v1/workouts?page=1&pageSize=1")
        .header("api-key", key)
        .header("accept", "application/json")
        .send()
        .await
    {
        Ok(response) => response.status().is_success(),
        Err(_) => false,
    }
}

/// `connectors.auth.status`: which connectors hold a key — never the key itself.
pub fn status(data_dir: &Path) -> Result<Value, String> {
    let dir = data_dir.join("connectors");
    let mut connected = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") {
                if let Ok(body) = fs::read_to_string(entry.path()) {
                    if let Some(id) = serde_json::from_str::<Value>(&body)
                        .ok()
                        .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned))
                    {
                        connected.push(json!({ "id": id, "connected": true }));
                    }
                }
            }
        }
    }
    Ok(json!({ "connectors": connected }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_that_escape_the_dir_are_refused() {
        assert!(safe_id("../engine").is_err());
        assert!(safe_id("a/b").is_err());
        assert!(safe_id("").is_err());
        assert!(safe_id("hevy").is_ok());
    }

    #[test]
    fn set_then_status_round_trips_without_leaking_the_key() {
        let dir =
            std::env::temp_dir().join(format!("mundus-connectors-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let value = set(&dir, &json!({ "id": "hevy", "key": "secret" })).expect("set");
        assert_eq!(value["connected"], true);
        let snapshot = status(&dir).expect("status");
        assert_eq!(snapshot["connectors"][0]["id"], "hevy");
        assert!(
            snapshot.to_string().find("secret").is_none(),
            "the key must not leave"
        );
        let cleared = set(&dir, &json!({ "id": "hevy", "key": "" })).expect("clear");
        assert_eq!(cleared["connected"], false);
        assert_eq!(
            status(&dir).unwrap()["connectors"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
