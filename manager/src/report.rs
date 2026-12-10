//! «Сообщить об ошибке» / «Предложить идею»: страница присылает текст, Engine
//! прикладывает логи, креши и мету и заводит тикет. Ответ приходит в диалог,
//! а не в страницу, поэтому он живёт в `state.report`.

use std::sync::{Arc, Mutex};

use manager_nsh::ComponentContext;
use serde_json::{json, Value};

use crate::engine::{self, Engine};

/// Запускает отправку отчёта на своём потоке: поход в сеть не должен ждать
/// кадр. Страница видит «отправляем», пока ответа нет.
pub(crate) fn submit(context: ComponentContext, state: Arc<Mutex<Value>>, args: &Value) {
    let params = json!({
        "kind": args.get("kind").and_then(Value::as_str).unwrap_or("bug"),
        "title": args.get("title").and_then(Value::as_str).unwrap_or_default(),
        "description": args.get("description").and_then(Value::as_str).unwrap_or_default(),
        "window": args.get("window").and_then(Value::as_str).unwrap_or("3h"),
    });
    write(&context, &state, json!({ "state": "sending" }));
    std::thread::spawn(move || {
        let answer = match Engine::new(engine::data_dir()).rpc("report.submit", params) {
            Ok(data) => json!({
                "state": "done",
                "identifier": data
                    .pointer("/issue/identifier")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                "url": data
                    .pointer("/issue/url")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            }),
            Err(error) => json!({ "state": "failed", "error": error }),
        };
        write(&context, &state, answer);
    });
}

/// Диалог закрыли: прошлый ответ больше не нужен.
pub(crate) fn dismiss(context: &ComponentContext, state: &Arc<Mutex<Value>>) {
    write(context, state, Value::Null);
}

fn write(context: &ComponentContext, state: &Arc<Mutex<Value>>, report: Value) {
    let Ok(mut state) = state.lock() else {
        return;
    };
    if let Some(object) = state.as_object_mut() {
        object.insert("report".into(), report);
    }
    context.emit("state", state.clone());
}
