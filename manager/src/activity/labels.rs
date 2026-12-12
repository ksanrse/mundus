use super::{AppTime, Engine, HashMap, Value, MAX_BLOCKS};
use serde_json::json;

pub(super) fn resolve(
    engine: &Engine,
    times: &mut HashMap<String, AppTime>,
) -> Result<HashMap<String, String>, String> {
    let ids = times.keys().collect::<Vec<_>>();
    let mut labels = HashMap::new();
    for batch in ids.chunks(1000) {
        let reply = engine.rpc("usage.apps.labels", json!({ "app_ids": batch }))?;
        for (id, row) in reply
            .as_object()
            .ok_or("Некорректный ответ со списком приложений")?
        {
            let Some(canonical) = row
                .get("canonicalId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(name) = row
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            labels.insert(id.clone(), (canonical.to_owned(), name.to_owned()));
        }
    }
    Ok(group(times, labels))
}

fn group(
    times: &mut HashMap<String, AppTime>,
    labels: HashMap<String, (String, String)>,
) -> HashMap<String, String> {
    let mut names = HashMap::new();
    for (id, time) in std::mem::take(times) {
        let key = match labels.get(&id) {
            Some((canonical, name)) => {
                names.insert(canonical.clone(), name.clone());
                canonical.clone()
            }
            None => id,
        };
        let merged = times.entry(key).or_default();
        merged.active_ms += time.active_ms;
        merged.idle_ms += time.idle_ms;
        merged.blocks.extend(time.blocks);
    }
    for time in times.values_mut() {
        time.blocks
            .sort_unstable_by_key(|block| (block.start_ms, block.end_ms, block.idle));
        time.blocks.truncate(MAX_BLOCKS);
    }
    names
}

#[test]
fn old_install_and_update_share_one_row_without_losing_unknown_apps() {
    let mut times = HashMap::from([
        (
            "v1".into(),
            AppTime {
                active_ms: 10,
                ..Default::default()
            },
        ),
        (
            "v2".into(),
            AppTime {
                active_ms: 5,
                idle_ms: 2,
                ..Default::default()
            },
        ),
        (
            "other".into(),
            AppTime {
                active_ms: 8,
                ..Default::default()
            },
        ),
    ]);
    let labels = HashMap::from([
        ("v1".into(), ("v2".into(), "Example".into())),
        ("v2".into(), ("v2".into(), "Example".into())),
    ]);
    let names = group(&mut times, labels);
    assert_eq!(names["v2"], "Example");
    assert_eq!(times.len(), 2);
    assert_eq!(times["v2"].active_ms, 15);
    assert_eq!(times["v2"].idle_ms, 2);
    assert_eq!(times["other"].active_ms, 8);
}
