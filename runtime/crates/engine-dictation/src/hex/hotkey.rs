use std::path::Path;

use serde_json::{json, Value};

use super::{
    base_url, build_client, read_discovery, resolve_active_model, verify_health, DiscoveryRecord,
    HexStatus, DISCOVERY_FILENAME, ERR_HOTKEY_CONFLICT, ERR_INSTALL_HEX, ERR_SELECT_MODEL,
    ERR_UPDATE_HEX, SETTINGS_FILENAME,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedHotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
    pub fn_key: bool,
    pub key: Option<String>,
}

impl NormalizedHotkey {
    pub fn is_empty(&self) -> bool {
        !self.ctrl
            && !self.alt
            && !self.shift
            && !self.super_key
            && !self.fn_key
            && self.key.is_none()
    }
}

pub fn platform_default_hex_hotkey() -> &'static str {
    if cfg!(windows) {
        "control+space"
    } else if cfg!(target_os = "macos") {
        "option"
    } else {
        "option+space"
    }
}

pub fn normalize_hotkey(raw: &str) -> NormalizedHotkey {
    let mut out = NormalizedHotkey::default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return out;
    }
    for token in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" | "left-control" | "right-control" | "lctrl" | "rctrl"
            | "controlleft" | "controlright" => {
                out.ctrl = true;
            }
            "alt" | "option" | "opt" | "left-alt" | "right-alt" | "left-option"
            | "right-option" | "altleft" | "altright" => {
                out.alt = true;
            }
            "shift" | "left-shift" | "right-shift" | "lshift" | "rshift" | "shiftleft"
            | "shiftright" => {
                out.shift = true;
            }
            "super" | "cmd" | "command" | "win" | "windows" | "meta" | "left-super"
            | "right-super" | "left-command" | "right-command" | "metaleft" | "metaright" => {
                out.super_key = true;
            }
            "fn" | "function" => {
                out.fn_key = true;
            }
            ";" | "semicolon" => {
                out.key = Some(";".into());
            }
            "space" | "spacebar" | " " => {
                out.key = Some("space".into());
            }
            "esc" | "escape" => {
                out.key = Some("escape".into());
            }
            "return" | "enter" => {
                out.key = Some("enter".into());
            }
            "backquote" | "grave" | "`" => {
                out.key = Some("`".into());
            }
            "minus" | "-" => {
                out.key = Some("-".into());
            }
            "equal" | "equals" | "=" => {
                out.key = Some("=".into());
            }
            " comma" | "comma" | "," => {
                out.key = Some(",".into());
            }
            "period" | "." => {
                out.key = Some(".".into());
            }
            "slash" | "/" => {
                out.key = Some("/".into());
            }
            "backslash" | "\\" => {
                out.key = Some("\\".into());
            }
            "bracketleft" | "[" => {
                out.key = Some("[".into());
            }
            "bracketright" | "]" => {
                out.key = Some("]".into());
            }
            "quote" | "'" => {
                out.key = Some("'".into());
            }
            other => {
                let normalized = other
                    .strip_prefix("key")
                    .filter(|rest| rest.len() == 1)
                    .or_else(|| other.strip_prefix("digit").filter(|rest| rest.len() == 1))
                    .unwrap_or(other);
                out.key = Some(normalized.to_string());
            }
        }
    }
    out
}

pub fn hotkeys_match(a: &str, b: &str) -> bool {
    let na = normalize_hotkey(a);
    let nb = normalize_hotkey(b);
    !na.is_empty() && na == nb
}

pub fn read_hex_hotkey_from_disk(support_dir: &Path) -> String {
    let path = support_dir.join(SETTINGS_FILENAME);
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(val) = serde_json::from_str::<Value>(&text) {
            if let Some(hk) = parse_hotkey_from_settings_json(&val) {
                return hk;
            }
        }
    }
    platform_default_hex_hotkey().to_string()
}

fn extract_chord_part(item: &Value) -> Option<&str> {
    item.as_str()
        .or_else(|| item.get("modifier").and_then(Value::as_str))
        .or_else(|| item.get("label").and_then(Value::as_str))
        .or_else(|| item.get("key").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn parse_hotkey_value(hk_val: &Value) -> Option<String> {
    if let Some(s) = hk_val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(s.to_owned());
    }
    if let Some(arr) = hk_val
        .get("keys")
        .and_then(Value::as_array)
        .or_else(|| hk_val.as_array())
    {
        let parts: Vec<&str> = arr.iter().filter_map(extract_chord_part).collect();
        if !parts.is_empty() {
            return Some(parts.join("+"));
        }
    }
    if let Some(modifiers) = hk_val.get("modifiers") {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(arr) = modifiers.as_array() {
            parts.extend(arr.iter().filter_map(extract_chord_part));
        } else if let Some(obj) = modifiers.as_object() {
            for (k, v) in obj {
                if !v.is_null() && v.as_bool() != Some(false) {
                    parts.push(k.as_str());
                }
            }
        }
        if let Some(key_val) = hk_val.get("key") {
            if let Some(key) = extract_chord_part(key_val) {
                parts.push(key);
            }
        }
        if !parts.is_empty() {
            return Some(parts.join("+"));
        }
    }
    None
}

fn parse_hotkey_from_settings_json(val: &Value) -> Option<String> {
    val.get("dictation_hotkey")
        .or_else(|| val.get("dictationHotkey"))
        .or_else(|| val.pointer("/hotkeys/dictation"))
        .and_then(parse_hotkey_value)
}

pub async fn read_hex_hotkey(
    client: &reqwest::Client,
    support_dir: &Path,
    record: Option<&DiscoveryRecord>,
) -> String {
    if let Some(rec) = record {
        let url = format!("{}/control", base_url(rec.port));
        if let Ok(resp) = client
            .post(&url)
            .bearer_auth(&rec.token)
            .json(&json!({
                "version": 4,
                "command": "settings-get",
                "key": "dictation_hotkey"
            }))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(body) = resp.json::<Value>().await {
                    if let Some(hk) = extract_control_setting_string(&body) {
                        return hk;
                    }
                }
            }
        }
    }
    read_hex_hotkey_from_disk(support_dir)
}

pub async fn check_hotkey_conflict(
    client: &reqwest::Client,
    support_dir: &Path,
    record: Option<&DiscoveryRecord>,
    mundus_hotkey: &str,
) -> Result<(), String> {
    let hex_hotkey = read_hex_hotkey(client, support_dir, record).await;
    if hotkeys_match(mundus_hotkey, &hex_hotkey) {
        return Err(ERR_HOTKEY_CONFLICT.to_string());
    }
    Ok(())
}

pub(super) async fn read_configured_model(
    client: &reqwest::Client,
    support_dir: &Path,
    record: &DiscoveryRecord,
) -> Option<String> {
    if let Some(model) = read_model_from_settings_file(support_dir) {
        return Some(model);
    }
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "version": 4,
            "command": "settings-get",
            "key": "transcription.model"
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    extract_control_setting_string(&body)
}

fn read_model_from_settings_file(support_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(support_dir.join(SETTINGS_FILENAME)).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    val.pointer("/transcription/model")
        .or_else(|| val.get("transcription.model"))
        .or_else(|| val.get("selectedModel"))
        .or_else(|| val.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(crate) fn extract_control_setting_string(body: &Value) -> Option<String> {
    if let Some(arr) = body.get("settings").and_then(Value::as_array) {
        for item in arr {
            if let Some(val) = item.get("value") {
                if let Some(s) = parse_hotkey_value(val) {
                    return Some(s);
                }
            }
        }
    }
    body.get("value").and_then(parse_hotkey_value)
}

pub async fn probe_status(support_dir: &Path, mundus_hotkey: &str) -> HexStatus {
    let has_discovery = support_dir.join(DISCOVERY_FILENAME).is_file();
    let has_settings = support_dir.join(SETTINGS_FILENAME).is_file();
    let installed = has_discovery || has_settings;
    let hex_hotkey_fallback = read_hex_hotkey_from_disk(support_dir);

    let record = match read_discovery(support_dir) {
        Ok(r) => r,
        Err(err) => {
            if err == ERR_UPDATE_HEX {
                let raw_api = std::fs::read_to_string(support_dir.join(DISCOVERY_FILENAME))
                    .ok()
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .and_then(|v| {
                        v.get("apiVersion")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    });
                return HexStatus {
                    state: "incompatible".into(),
                    installed: true,
                    running: true,
                    compatible: false,
                    version: None,
                    api_version: raw_api,
                    model: None,
                    hotkey_conflict: false,
                    hex_hotkey: Some(hex_hotkey_fallback),
                    error: Some(ERR_UPDATE_HEX.into()),
                };
            }
            let state = if installed {
                "not_running"
            } else {
                "not_installed"
            };
            return HexStatus {
                state: state.into(),
                installed,
                running: false,
                compatible: false,
                version: None,
                api_version: None,
                model: None,
                hotkey_conflict: false,
                hex_hotkey: installed.then_some(hex_hotkey_fallback),
                error: Some(ERR_INSTALL_HEX.into()),
            };
        }
    };

    let client = build_client();
    let (version, api_version) = match verify_health(&client, &record).await {
        Ok(res) => res,
        Err(err) => {
            if err == ERR_UPDATE_HEX {
                return HexStatus {
                    state: "incompatible".into(),
                    installed: true,
                    running: true,
                    compatible: false,
                    version: None,
                    api_version: Some(record.api_version),
                    model: None,
                    hotkey_conflict: false,
                    hex_hotkey: Some(hex_hotkey_fallback),
                    error: Some(ERR_UPDATE_HEX.into()),
                };
            }
            return HexStatus {
                state: "not_running".into(),
                installed: true,
                running: false,
                compatible: false,
                version: None,
                api_version: None,
                model: None,
                hotkey_conflict: false,
                hex_hotkey: Some(hex_hotkey_fallback),
                error: Some(ERR_INSTALL_HEX.into()),
            };
        }
    };

    let hex_hotkey = read_hex_hotkey(&client, support_dir, Some(&record)).await;
    let hotkey_conflict = hotkeys_match(mundus_hotkey, &hex_hotkey);
    let model = resolve_active_model(&client, support_dir, &record)
        .await
        .ok();

    if hotkey_conflict {
        return HexStatus {
            state: "hotkey_conflict".into(),
            installed: true,
            running: true,
            compatible: true,
            version,
            api_version: Some(api_version),
            model,
            hotkey_conflict: true,
            hex_hotkey: Some(hex_hotkey),
            error: Some(ERR_HOTKEY_CONFLICT.into()),
        };
    }

    if model.is_none() {
        return HexStatus {
            state: "model_not_ready".into(),
            installed: true,
            running: true,
            compatible: true,
            version,
            api_version: Some(api_version),
            model: None,
            hotkey_conflict: false,
            hex_hotkey: Some(hex_hotkey),
            error: Some(ERR_SELECT_MODEL.into()),
        };
    }

    HexStatus {
        state: "ready".into(),
        installed: true,
        running: true,
        compatible: true,
        version,
        api_version: Some(api_version),
        model,
        hotkey_conflict: false,
        hex_hotkey: Some(hex_hotkey),
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stored_chord_and_legacy_hotkey_formats() {
        let chord = serde_json::json!({
            "dictation_hotkey": {
                "keys": [
                    { "modifier": "control", "side": "any" },
                    { "code": 49, "label": "Space" }
                ]
            }
        });
        let parsed = parse_hotkey_from_settings_json(&chord).expect("stored chord");
        assert!(hotkeys_match(&parsed, "Ctrl+Space"));

        let legacy = serde_json::json!({
            "dictation_hotkey": {
                "modifiers": { "control": null, "option": "either", "shift": null, "command": null },
                "key": { "code": 49, "label": "Space" }
            }
        });
        let parsed_legacy = parse_hotkey_from_settings_json(&legacy).expect("legacy format");
        assert!(hotkeys_match(&parsed_legacy, "Alt+Space"));
    }
}
