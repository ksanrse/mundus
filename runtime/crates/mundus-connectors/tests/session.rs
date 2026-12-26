//! Persisted multi-call VM sessions (contract v3 streaming imports): the
//! entry is loaded ONCE via `load_entry` and `main` is called per window via
//! `call_main` on the SAME VM, so VM globals — the entry's parse state —
//! survive between windows. The one-shot `run_connector` path is unchanged.

use std::sync::{Arc, Mutex};

use mundus_connectors::{ConnectorError, ConnectorVm, HostOps, VmLimits};
use serde_json::{json, Value};

#[derive(Default)]
struct FakeHost {
    calls: Mutex<Vec<(String, Value)>>,
}

impl HostOps for FakeHost {
    fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        self.calls
            .lock()
            .expect("calls lock")
            .push((operation.to_owned(), params.clone()));
        Ok(json!({ "operation": operation, "echo": params }))
    }
}

fn vm() -> ConnectorVm {
    ConnectorVm::new(VmLimits::default()).expect("vm")
}

#[test]
fn vm_globals_persist_across_call_main_windows() {
    let vm = vm();
    vm.load_entry(
        r#"
var STATE = { windows: 0, carry: "" };
function main(input) {
  STATE.windows += 1;
  STATE.carry += input.stream.text;
  return { windows: STATE.windows, carry: STATE.carry };
}
"#,
    )
    .expect("load entry");
    let first = vm
        .call_main(Some(
            &json!({ "stream": { "seq": 0, "text": "ab", "done": false } }),
        ))
        .expect("window 1");
    assert_eq!(first["windows"], json!(1));
    assert_eq!(first["carry"], json!("ab"));
    let second = vm
        .call_main(Some(
            &json!({ "stream": { "seq": 1, "text": "cd", "done": true } }),
        ))
        .expect("window 2");
    assert_eq!(
        second["windows"],
        json!(2),
        "VM globals must persist across calls"
    );
    assert_eq!(second["carry"], json!("abcd"));
}

#[test]
fn call_main_without_load_entry_is_a_js_error() {
    let vm = vm();
    let error = vm
        .call_main(Some(
            &json!({ "stream": { "seq": 0, "text": "x", "done": true } }),
        ))
        .expect_err("main is not defined on a fresh VM");
    assert!(
        matches!(error, ConnectorError::Js(_)),
        "expected a Js error, got: {error}"
    );
}

#[test]
fn sdk_global_persists_across_windows_on_one_vm() {
    let host = Arc::new(FakeHost::default());
    let vm = vm();
    vm.install_sdk(host.clone(), "demo", &["objects.list".to_string()])
        .expect("install sdk");
    vm.load_entry(
        r#"
function main(input) {
  return { listed: mundus.objects.list({ ids: [input.id] }) };
}
"#,
    )
    .expect("load entry");
    vm.call_main(Some(&json!({ "id": "w1" })))
        .expect("window 1");
    vm.call_main(Some(&json!({ "id": "w2" })))
        .expect("window 2");
    assert_eq!(
        host.calls.lock().expect("calls lock").len(),
        2,
        "the SDK global and its dispatch persist across windows — no sdk.rs change needed"
    );
}

#[test]
fn run_connector_one_shot_path_is_unchanged() {
    let vm = vm();
    let entry = r#"
var STATE = { runs: 0 };
function main(input) {
  STATE.runs += 1;
  return { runs: STATE.runs, echo: input === undefined ? null : input };
}
"#;
    let first = vm
        .run_connector(entry, Some(&json!({ "a": 1 })))
        .expect("one-shot run 1");
    assert_eq!(first["runs"], json!(1));
    assert_eq!(first["echo"], json!({ "a": 1 }));
    // One-shot runs re-evaluate the entry every time: no state leaks between
    // runs, exactly as before the session API existed.
    let second = vm
        .run_connector(entry, Some(&json!({ "a": 2 })))
        .expect("one-shot run 2");
    assert_eq!(
        second["runs"],
        json!(1),
        "one-shot runs must not share state"
    );
    assert_eq!(second["echo"], json!({ "a": 2 }));
    // Undefined input still passes through as undefined.
    let third = vm.run_connector(entry, None).expect("one-shot run 3");
    assert_eq!(third["echo"], json!(null));
}

#[test]
fn load_entry_reports_js_errors() {
    let vm = vm();
    let error = vm.load_entry("function main( {").expect_err("syntax error");
    assert!(
        matches!(error, ConnectorError::Js(_)),
        "expected a Js error, got: {error}"
    );
}
