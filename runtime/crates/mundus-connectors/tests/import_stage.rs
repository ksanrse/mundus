//! The `mundus.import.stage` SDK op (streaming-import variant B): the
//! allowlist entry, the permission gate (the SAME manifest permission as
//! `objects.upsert`), prelude exposure in import-session VMs only, and the
//! fail-closed host default for hosts without a stage spool.

use std::sync::{Arc, Mutex};

use mundus_connectors::{dispatch_sdk_call, ConnectorVm, HostOps, SdkOptions, VmLimits};
use serde_json::{json, Value};

/// A host that records every staged call and answers per the stage contract.
#[derive(Default)]
struct FakeHost {
    staged: Mutex<Vec<(String, Value)>>,
}

impl HostOps for FakeHost {
    fn call(&self, operation: &str, _params: Value) -> Result<Value, String> {
        Err(format!("{operation} is not available in this test"))
    }

    fn call_import_stage(&self, operation: &str, params: Value) -> Result<Value, String> {
        self.staged
            .lock()
            .expect("staged lock")
            .push((operation.to_owned(), params));
        Ok(json!({ "ok": true, "staged": 1 }))
    }
}

fn session_vm(host: Arc<FakeHost>, permissions: &[&str]) -> ConnectorVm {
    let vm = ConnectorVm::new(VmLimits::default()).expect("vm");
    let permissions: Vec<String> = permissions.iter().map(|p| (*p).to_owned()).collect();
    vm.install_sdk_with_options(
        host,
        "demo",
        &permissions,
        SdkOptions {
            expose_import_stage: true,
        },
    )
    .expect("install sdk");
    vm
}

#[test]
fn stage_operation_with_upsert_permission_reaches_the_host() {
    let host = Arc::new(FakeHost::default());
    let result = dispatch_sdk_call(
        host.as_ref(),
        "demo",
        &["objects.upsert".to_owned()],
        "import.stage",
        r#"{"seq":0,"identityKey":"a","payload":{"x":1}}"#,
    )
    .expect("stage call");
    let value: Value = serde_json::from_str(&result).expect("result json");
    assert_eq!(value["ok"], json!(true));
    let staged = host.staged.lock().expect("staged lock");
    assert_eq!(staged.len(), 1, "exactly one host staging call");
    assert_eq!(staged[0].0, "import.stage");
    assert_eq!(staged[0].1["identityKey"], json!("a"));
    assert_eq!(staged[0].1["payload"]["x"], json!(1));
}

#[test]
fn stage_operation_without_upsert_permission_is_refused_before_the_host() {
    let host = Arc::new(FakeHost::default());
    let error = dispatch_sdk_call(
        host.as_ref(),
        "demo",
        &["objects.list".to_owned()],
        "import.stage",
        "{}",
    )
    .expect_err("staging requires the objects.upsert permission");
    assert!(
        error.contains("has not declared permission"),
        "got: {error}"
    );
    assert!(
        error.contains("objects.upsert"),
        "the refusal names the required manifest permission: {error}"
    );
    assert!(
        host.staged.lock().expect("staged lock").is_empty(),
        "the host must not be called"
    );
}

#[test]
fn one_shot_vm_does_not_expose_mundus_import() {
    let host = Arc::new(FakeHost::default());
    let vm = ConnectorVm::new(VmLimits::default()).expect("vm");
    vm.install_sdk(host, "demo", &["objects.upsert".to_owned()])
        .expect("install sdk");
    let hidden: bool = vm
        .eval("typeof mundus.import === 'undefined'")
        .expect("eval");
    assert!(hidden, "one-shot runs must not expose mundus.import");
    let fallback: bool = vm
        .eval("typeof mundus.import?.stage === 'undefined'")
        .expect("eval");
    assert!(
        fallback,
        "the legacy fallback check must see no stage op in a one-shot run"
    );
}

#[test]
fn import_session_vm_exposes_mundus_import_stage() {
    let host = Arc::new(FakeHost::default());
    let vm = session_vm(Arc::clone(&host), &["objects.upsert"]);
    let json: String = vm
        .eval(r#"JSON.stringify(mundus.import.stage({seq: 0, identityKey: "a", payload: {x: 1}}))"#)
        .expect("stage call");
    let result: Value = serde_json::from_str(&json).expect("result json");
    assert_eq!(result["ok"], json!(true));
    assert_eq!(result["staged"], json!(1));
    assert_eq!(host.staged.lock().expect("staged lock").len(), 1);
}

#[test]
fn import_session_vm_stage_without_permission_throws() {
    let host = Arc::new(FakeHost::default());
    let vm = session_vm(Arc::clone(&host), &[]);
    let error = vm
        .eval::<String>(r#"mundus.import.stage({seq: 0, identityKey: "a", payload: {}})"#)
        .expect_err("undeclared permission must throw");
    assert!(
        error.to_string().contains("has not declared permission"),
        "got: {error}"
    );
    assert!(host.staged.lock().expect("staged lock").is_empty());
}

#[test]
fn host_without_stage_support_refuses_the_call() {
    struct NoStageHost;
    impl HostOps for NoStageHost {
        fn call(&self, operation: &str, _params: Value) -> Result<Value, String> {
            Err(format!("{operation} unavailable"))
        }
        // call_import_stage keeps the fail-closed default.
    }
    let error = dispatch_sdk_call(
        &NoStageHost,
        "demo",
        &["objects.upsert".to_owned()],
        "import.stage",
        "{}",
    )
    .expect_err("the default host refuses staging");
    assert!(error.contains("refuses import staging"), "got: {error}");
}
