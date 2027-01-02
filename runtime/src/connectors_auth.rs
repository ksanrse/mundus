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
        if id == mundus_node::huawei_auth::CONNECTOR_ID {
            mundus_node::huawei_auth::clear_auxiliary_files(data_dir);
        }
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
/// itself never comes back. How a key is checked is the connector's own declarative
/// spec in connectors/registry.json, not a match arm here.
pub async fn check(params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).unwrap_or("");
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let nonce = params.get("nonce").cloned().unwrap_or(Value::Null);
    let spec = verify_spec(id)?;
    let ok = key_valid(&spec, key).await;
    Ok(json!({ "id": id, "ok": ok, "nonce": nonce }))
}

/// The connector registry, embedded at build time: the same file the Manager's
/// store page renders.
const REGISTRY_JSON: &str = include_str!("../../connectors/registry.json");

/// One connector's verify spec: the URL to call and the headers to send, with
/// `{key}` in a header value standing for the key being checked.
struct VerifySpec {
    url: String,
    headers: Vec<(String, String)>,
}

/// Reads the connector's verify spec out of the registry. A connector without
/// one is refused the same way the old match arm refused an unknown id.
fn verify_spec(id: &str) -> Result<VerifySpec, String> {
    let registry: Value =
        serde_json::from_str(REGISTRY_JSON).map_err(|e| format!("connectors registry: {e}"))?;
    let no_verifier = || format!("no verifier for connector {id:?}");
    let connector = registry
        .get("connectors")
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter()
                .find(|c| c.get("id").and_then(Value::as_str) == Some(id))
        })
        .ok_or_else(no_verifier)?;
    let verify = connector.get("verify").ok_or_else(no_verifier)?;
    let url = verify
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("connector {id:?} verify spec has no url"))?
        .to_owned();
    let headers = verify
        .get("headers")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(name, value)| value.as_str().map(|v| (name.clone(), v.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Ok(VerifySpec { url, headers })
}

/// The verify call, built but not sent: one GET to the spec's URL with the
/// spec's headers, `{key}` in a header value replaced by the key being checked.
fn verify_request(
    client: &reqwest::Client,
    spec: &VerifySpec,
    key: &str,
) -> Result<reqwest::Request, reqwest::Error> {
    let mut request = client.get(&spec.url);
    for (name, value) in &spec.headers {
        let value = value.replace("{key}", key);
        request = request.header(name.as_str(), value.as_str());
    }
    request.build()
}

/// One cheap call with the key, per the connector's spec: any 2xx means it is
/// accepted.
async fn key_valid(spec: &VerifySpec, key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    let Ok(client) = engine_base::http::client_builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
    else {
        return false;
    };
    let Ok(request) = verify_request(&client, spec, key) else {
        return false;
    };
    match client.execute(request).await {
        Ok(response) => response.status().is_success(),
        Err(_) => false,
    }
}

/// `connectors.auth.oauth.begin { id }`: starts an OAuth login flow and returns
/// `{ id, authUrl, completionUrl }`.
pub async fn oauth_begin(data_dir: &Path, params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).unwrap_or("");
    if id != mundus_node::huawei_auth::CONNECTOR_ID {
        return Err(format!("OAuth login is not supported for connector {id:?}"));
    }
    mundus_node::huawei_auth::begin_login(data_dir).await
}

/// `connectors.auth.oauth.complete { id, callbackUrl }`: validates the callback,
/// exchanges the code for a verified session, stores it `0600`, and returns
/// non-secret connection metadata.
pub async fn oauth_complete(data_dir: &Path, params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).unwrap_or("");
    if id != mundus_node::huawei_auth::CONNECTOR_ID {
        return Err(format!("OAuth login is not supported for connector {id:?}"));
    }
    let callback_url = params
        .get("callbackUrl")
        .and_then(Value::as_str)
        .unwrap_or("");
    mundus_node::huawei_auth::complete_login(data_dir, callback_url).await
}

/// `connectors.auth.oauth.cancel { id }`: clears any pending OAuth attempt.
pub async fn oauth_cancel(data_dir: &Path, params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).unwrap_or("");
    if id != mundus_node::huawei_auth::CONNECTOR_ID {
        return Err(format!("OAuth login is not supported for connector {id:?}"));
    }
    mundus_node::huawei_auth::cancel_login(data_dir).await
}

/// `connectors.auth.status`: which connectors hold a key or OAuth session — never secrets.
pub fn status(data_dir: &Path) -> Result<Value, String> {
    let dir = data_dir.join("connectors");
    let mut connected = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".json")
                || name.ends_with(".pending.json")
                || name.ends_with(".refresh.json")
            {
                continue;
            }
            if let Ok(body) = fs::read_to_string(entry.path()) {
                if let Ok(parsed) = serde_json::from_str::<Value>(&body) {
                    if let Some(id) = parsed.get("id").and_then(Value::as_str) {
                        if parsed.get("kind").and_then(Value::as_str) == Some("huawei_oauth") {
                            let info = mundus_node::huawei_auth::status_info(data_dir);
                            if info["connected"] == true {
                                connected.push(info);
                            }
                        } else {
                            connected.push(json!({ "id": id, "connected": true }));
                        }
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
    fn verify_spec_comes_from_the_registry() {
        let spec = verify_spec("hevy").expect("hevy carries a verify spec");
        assert_eq!(
            spec.url,
            "https://api.hevyapp.com/v1/workouts?page=1&pageSize=1"
        );
        assert!(spec
            .headers
            .iter()
            .any(|(name, value)| name == "api-key" && value == "{key}"));
        assert!(spec
            .headers
            .iter()
            .any(|(name, value)| name == "accept" && value == "application/json"));
        match verify_spec("no-such-connector") {
            Err(error) => assert!(error.contains("no verifier"), "{error}"),
            Ok(_) => panic!("an unknown connector must not verify"),
        }
    }

    #[test]
    fn the_key_lands_in_the_header_the_spec_names() {
        let spec = verify_spec("hevy").expect("hevy carries a verify spec");
        let client = engine_base::http::client_builder()
            .build()
            .expect("client builds");
        let request = verify_request(&client, &spec, "secret-key").expect("request builds");
        assert_eq!(
            request.url().as_str(),
            "https://api.hevyapp.com/v1/workouts?page=1&pageSize=1"
        );
        assert_eq!(
            request
                .headers()
                .get("api-key")
                .and_then(|value| value.to_str().ok()),
            Some("secret-key")
        );
        assert_eq!(
            request
                .headers()
                .get("accept")
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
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
