use serde_json::Value;

use super::HexModelEntry;

pub(super) fn parse_raw_models(body: &Value) -> Vec<Value> {
    body.get("models")
        .and_then(Value::as_array)
        .or_else(|| body.as_array())
        .cloned()
        .unwrap_or_default()
}

pub(super) fn model_id_of(m: &Value) -> Option<String> {
    m.get("id")
        .or_else(|| m.get("model"))
        .or_else(|| m.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn model_name_of(m: &Value, id: &str) -> String {
    let raw = m
        .get("name")
        .or_else(|| m.get("displayName"))
        .or_else(|| m.get("display_name"))
        .or_else(|| m.get("label"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if id == "parakeet_ultra" && raw.is_none_or(|n| n == id || n == "parakeet-ultra") {
        return "Parakeet Ultra".to_owned();
    }
    raw.unwrap_or(id).to_owned()
}

pub(super) fn is_installed(m: &Value) -> bool {
    m.get("installed")
        .and_then(Value::as_bool)
        .or_else(|| m.get("downloaded").and_then(Value::as_bool))
        .unwrap_or(false)
}

fn is_verified(m: &Value, installed: bool) -> bool {
    m.get("verified")
        .and_then(Value::as_bool)
        .unwrap_or(installed)
}

fn download_bytes_of(m: &Value) -> Option<u64> {
    m.get("downloadBytes")
        .or_else(|| m.get("download_bytes"))
        .or_else(|| m.get("sizeBytes"))
        .or_else(|| m.get("size_bytes"))
        .or_else(|| m.get("bytes"))
        .and_then(Value::as_u64)
}

pub(crate) fn pick_active_model(models: &[Value], configured: Option<&str>) -> Option<String> {
    if let Some(cfg_model) = configured {
        if models
            .iter()
            .any(|m| is_installed(m) && model_id_of(m).as_deref() == Some(cfg_model))
        {
            return Some(cfg_model.to_owned());
        }
    }
    if let Some(selected) = models.iter().find(|m| {
        is_installed(m)
            && (m.get("selected").and_then(Value::as_bool) == Some(true)
                || m.get("active").and_then(Value::as_bool) == Some(true))
    }) {
        if let Some(id) = model_id_of(selected) {
            return Some(id);
        }
    }
    if let Some(first_verified) = models
        .iter()
        .find(|m| is_installed(m) && is_verified(m, true))
    {
        if let Some(id) = model_id_of(first_verified) {
            return Some(id);
        }
    }
    models
        .iter()
        .find(|m| is_installed(m))
        .and_then(model_id_of)
}

pub(super) fn build_model_entries(raw: &[Value], active: Option<&str>) -> Vec<HexModelEntry> {
    let mut entries: Vec<HexModelEntry> = raw
        .iter()
        .filter_map(|m| {
            let id = model_id_of(m)?;
            let installed = is_installed(m);
            let verified = is_verified(m, installed);
            let selected = active == Some(id.as_str());
            Some(HexModelEntry {
                name: model_name_of(m, &id),
                id,
                installed,
                verified,
                selected,
                download_bytes: download_bytes_of(m),
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        (!a.selected)
            .cmp(&!b.selected)
            .then_with(|| (!a.installed).cmp(&!b.installed))
            .then_with(|| (a.id != "parakeet_ultra").cmp(&(b.id != "parakeet_ultra")))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}
