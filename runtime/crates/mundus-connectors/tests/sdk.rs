//! SDK allowlist and permission checks: legit ops PASS, everything else
//! FAILS before reaching the host.

use std::sync::{Arc, Mutex};

use mundus_connectors::{
    dispatch_sdk_call, ConnectorVm, HostOps, VmLimits, SDK_OPERATIONS, SDK_PRELUDE,
};
use serde_json::{json, Value};

/// A host that records every call and echoes it back as JSON.
#[derive(Default)]
struct FakeHost {
    calls: Mutex<Vec<(String, Value)>>,
    writes: Mutex<Vec<(String, Value)>>,
}

impl FakeHost {
    fn calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().expect("calls lock").clone()
    }

    fn writes(&self) -> Vec<(String, Value)> {
        self.writes.lock().expect("writes lock").clone()
    }
}

impl HostOps for FakeHost {
    fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        self.calls
            .lock()
            .expect("calls lock")
            .push((operation.to_owned(), params.clone()));
        Ok(json!({ "operation": operation, "echo": params }))
    }

    fn call_write(&self, operation: &str, params: Value) -> Result<Value, String> {
        self.writes
            .lock()
            .expect("writes lock")
            .push((operation.to_owned(), params.clone()));
        Ok(json!({ "operation": operation, "echo": params }))
    }
}

fn sdk_vm(host: Arc<FakeHost>, permissions: &[&str]) -> ConnectorVm {
    let vm = ConnectorVm::new(VmLimits::default()).expect("vm");
    let permissions: Vec<String> = permissions.iter().map(|p| (*p).to_owned()).collect();
    vm.install_sdk(host, "demo", &permissions)
        .expect("install sdk");
    vm
}

#[test]
fn allowlisted_operation_with_permission_reaches_the_host() {
    let host = Arc::new(FakeHost::default());
    let vm = sdk_vm(Arc::clone(&host), &["kv.get"]);
    let json: String = vm
        .eval("JSON.stringify(mundus.kv.get(\"alpha\"))")
        .expect("sdk call");
    let result: Value = serde_json::from_str(&json).expect("result json");
    assert_eq!(result["operation"], json!("kv.get"));
    assert_eq!(result["echo"]["key"], json!("alpha"));
    assert_eq!(
        host.calls(),
        vec![("kv.get".to_owned(), json!({ "key": "alpha" }))],
        "exactly one host call with the kernel operation name"
    );
}

#[test]
fn operation_without_declared_permission_is_refused_before_the_host() {
    let host = Arc::new(FakeHost::default());
    let vm = sdk_vm(Arc::clone(&host), &[]);
    let error = vm
        .eval::<String>("mundus.kv.get(\"alpha\")")
        .expect_err("undeclared permission must throw");
    assert!(
        error.to_string().contains("has not declared permission"),
        "got: {error}"
    );
    assert!(host.calls().is_empty(), "the host must not be called");
}

#[test]
fn operation_outside_the_allowlist_is_refused_before_the_host() {
    let host = Arc::new(FakeHost::default());
    let error = dispatch_sdk_call(
        host.as_ref(),
        "demo",
        &["objects.delete".to_owned()],
        "objects.delete",
        "{}",
    )
    .expect_err("a write op is not in the SDK allowlist");
    assert!(
        error.contains("not in the connector SDK allowlist"),
        "got: {error}"
    );
    assert!(host.calls().is_empty(), "the host must not be called");
}

#[test]
fn host_failure_surfaces_as_a_js_exception() {
    struct FailingHost;
    impl HostOps for FailingHost {
        fn call(&self, operation: &str, _params: Value) -> Result<Value, String> {
            Err(format!("{operation} is unavailable"))
        }
    }
    let vm = ConnectorVm::new(VmLimits::default()).expect("vm");
    vm.install_sdk(Arc::new(FailingHost), "demo", &["time.running".to_owned()])
        .expect("install sdk");
    let error = vm
        .eval::<String>("mundus.time.running({})")
        .expect_err("host failure must throw");
    assert!(error.to_string().contains("unavailable"), "got: {error}");
}

#[test]
fn raw_dispatch_function_is_not_reachable_from_js() {
    let host = Arc::new(FakeHost::default());
    let vm = sdk_vm(host, &["kv.get"]);
    let hidden: bool = vm
        .eval("typeof globalThis.__mundusDispatch==='undefined'")
        .expect("eval");
    assert!(
        hidden,
        "the raw dispatch global must be removed by the prelude"
    );
    let present: bool = vm.eval("typeof mundus==='object'").expect("eval");
    assert!(present, "the mundus global must exist");
}

#[test]
fn prelude_covers_every_allowlisted_operation() {
    for (operation, _, _) in SDK_OPERATIONS {
        assert!(
            SDK_PRELUDE.contains(operation),
            "SDK_PRELUDE must expose allowlisted operation {operation}"
        );
    }
}

#[test]
fn write_operation_with_permission_reaches_the_write_path() {
    let host = Arc::new(FakeHost::default());
    let vm = sdk_vm(Arc::clone(&host), &["objects.upsert"]);
    let json: String = vm
        .eval(concat!(
            "JSON.stringify(mundus.objects.upsert({",
            " id: \"w1\", typeId: \"core.workout\", props: {} }))"
        ))
        .expect("sdk write call");
    let result: Value = serde_json::from_str(&json).expect("result json");
    assert_eq!(result["operation"], json!("objects.upsert"));
    assert_eq!(result["echo"]["id"], json!("w1"));
    assert_eq!(
        host.writes(),
        vec![(
            "objects.upsert".to_owned(),
            json!({ "id": "w1", "typeId": "core.workout", "props": {} })
        )],
        "the write goes through call_write with the kernel operation name"
    );
    assert!(host.calls().is_empty(), "writes must not use the read path");
}

#[test]
fn write_operation_without_declared_permission_is_refused_before_the_host() {
    let host = Arc::new(FakeHost::default());
    let vm = sdk_vm(Arc::clone(&host), &["objects.list"]);
    let error = vm
        .eval::<String>(
            "mundus.objects.upsert({ id: \"w1\", typeId: \"core.workout\", props: {} })",
        )
        .expect_err("undeclared write permission must throw");
    assert!(
        error.to_string().contains("has not declared permission"),
        "got: {error}"
    );
    assert!(host.calls().is_empty(), "the host must not be called");
    assert!(host.writes().is_empty(), "the host must not be written to");
}

#[test]
fn read_operation_never_reaches_the_write_path() {
    let host = Arc::new(FakeHost::default());
    let vm = sdk_vm(Arc::clone(&host), &["objects.list"]);
    vm.eval::<String>("JSON.stringify(mundus.objects.list({}))")
        .expect("sdk read call");
    assert_eq!(host.calls().len(), 1);
    assert!(
        host.writes().is_empty(),
        "reads must not use the write path"
    );
}

#[test]
fn types_register_is_no_longer_allowlisted_and_metrics_ops_are_wired() {
    let host = Arc::new(FakeHost::default());
    let err = dispatch_sdk_call(
        host.as_ref(),
        "demo",
        &["types.register".to_owned()],
        "types.register",
        "{}",
    )
    .expect_err("types.register must be refused");
    assert!(
        err.contains("not in the connector SDK allowlist"),
        "got: {err}"
    );

    let vm = sdk_vm(
        Arc::clone(&host),
        &[
            "metrics.append",
            "metrics.query",
            "metrics.series",
            "metrics.catalog",
            "metrics.devices.list",
            "metrics.devices.upsert",
        ],
    );
    vm.eval::<String>("JSON.stringify(mundus.metrics.append({ samples: [] }))")
        .expect("metrics.append");
    vm.eval::<String>("JSON.stringify(mundus.metrics.query({ metric: \"steps\" }))")
        .expect("metrics.query");
    vm.eval::<String>("JSON.stringify(mundus.metrics.series({}))")
        .expect("metrics.series");
    vm.eval::<String>("JSON.stringify(mundus.metrics.catalog())")
        .expect("metrics.catalog");
    vm.eval::<String>("JSON.stringify(mundus.metrics.devices.list({}))")
        .expect("metrics.devices.list");
    vm.eval::<String>(
        "JSON.stringify(mundus.metrics.devices.upsert({ source: \"s\", deviceId: \"d\" }))",
    )
    .expect("metrics.devices.upsert");
    assert_eq!(host.writes().len(), 2);
    assert_eq!(host.writes()[0].0, "metrics.append");
    assert_eq!(host.writes()[1].0, "metrics.devices.upsert");
    assert_eq!(host.calls().len(), 4);
}

#[test]
fn host_that_does_not_opt_into_writes_refuses_them() {
    struct ReadOnlyHost;
    impl HostOps for ReadOnlyHost {
        fn call(&self, operation: &str, _params: Value) -> Result<Value, String> {
            Ok(json!({ "operation": operation }))
        }
        // call_write keeps the fail-closed default.
    }
    let vm = ConnectorVm::new(VmLimits::default()).expect("vm");
    vm.install_sdk(
        Arc::new(ReadOnlyHost),
        "demo",
        &["objects.upsert".to_owned()],
    )
    .expect("install sdk");
    let error = vm
        .eval::<String>(
            "mundus.objects.upsert({ id: \"w1\", typeId: \"core.workout\", props: {} })",
        )
        .expect_err("a read-only host must refuse writes");
    assert!(
        error.to_string().contains("refuses write operation"),
        "got: {error}"
    );
}
