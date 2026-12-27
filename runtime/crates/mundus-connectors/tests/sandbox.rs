//! Sandbox assertions, replicated from the owner-verified probe
//! (`mundus-vm26/probes/src/main.rs`, rquickjs Runtime/Context): no broad
//! stdlib globals, per-VM global isolation, interrupt handler stops
//! infinite loops, memory limit enforced. Escape attempts must FAIL.

use std::time::{Duration, Instant};

use mundus_connectors::{ConnectorVm, VmLimits};

fn vm() -> ConnectorVm {
    ConnectorVm::new(VmLimits::default()).expect("vm")
}

#[test]
fn no_broad_stdlib_globals() {
    let vm = vm();
    let none: bool = vm
        .eval(concat!(
            "['fetch','process','require','std','os','Deno','Bun','WebSocket']",
            ".every(k=>typeof globalThis[k]==='undefined')"
        ))
        .expect("eval");
    assert!(none, "broad stdlib globals must be undefined in the VM");
}

#[test]
fn globals_are_not_shared_between_vms() {
    let first = vm();
    let second = vm();
    first
        .eval::<()>("globalThis.testOnly=1")
        .expect("set global");
    let isolated: bool = second.eval("typeof testOnly==='undefined'").expect("eval");
    assert!(isolated, "globals must not leak between connector VMs");
}

#[test]
fn infinite_loop_is_interrupted_by_the_execution_timeout() {
    let vm = ConnectorVm::new(VmLimits {
        execution_timeout: Duration::from_millis(100),
        ..VmLimits::default()
    })
    .expect("vm");
    let started = Instant::now();
    let result = vm.eval::<()>("for(let i=0;i<10000000;i++){}");
    let error = result.expect_err("an infinite loop must be interrupted");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the interrupt must stop the loop promptly"
    );
    let message = error.to_string();
    assert!(
        message.contains("interrupted") || message.contains("Interrupt"),
        "the failure must be the interrupt handler firing, got: {message}"
    );
    // The deadline is disarmed after the run: quick scripts still pass.
    let two: i64 = vm.eval("1+1").expect("quick eval after an interrupt");
    assert_eq!(two, 2);
}

#[test]
fn memory_limit_is_enforced() {
    // Control: the default 16 MB limit allows an 8 MB ArrayBuffer.
    let default_vm = vm();
    default_vm
        .eval::<()>("void new ArrayBuffer(8*1024*1024)")
        .expect("8 MB fits the default limit");
    // A 4 MB limit refuses the same allocation.
    let small_vm = ConnectorVm::new(VmLimits {
        memory_limit_bytes: 4 * 1024 * 1024,
        ..VmLimits::default()
    })
    .expect("vm");
    let result = small_vm.eval::<()>("new ArrayBuffer(8*1024*1024)");
    let error = result.expect_err("an oversized ArrayBuffer must fail under the memory limit");
    let message = error.to_string();
    assert!(
        message.contains("memory") || message.contains("Memory"),
        "the failure must be the memory limit, got: {message}"
    );
}
