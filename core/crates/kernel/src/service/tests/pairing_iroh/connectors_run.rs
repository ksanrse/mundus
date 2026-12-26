//! End-to-end `connectors.run` over the management channel between two
//! fully paired services on iroh loopback, with a stub host runtime on the
//! target (the real QuickJS-backed runtime is exercised in the mundus-node
//! integration test; here the wire path, the fail-closed matrix and the
//! refusal-detail threading are what matter).

use super::*;
use ::domain::sync_contracts::wire::MgmtParamsWire;

/// The mgmt_v1 capability is only negotiated on HMAC-authenticated offers,
/// so both endpoints run with a shared auth secret — the same arrangement
/// the other mgmt pairing tests use.
const MGMT_TEST_SECRET: &str = "connectors-run-test-secret";

fn secret_iroh_params(device_id: &str, name: &str) -> StartSyncParams {
    StartSyncParams {
        auth_secret: Some(MGMT_TEST_SECRET.to_string()),
        ..iroh_params(device_id, name, None)
    }
}

/// One recorded run request: the id, the version and the optional data input.
type RecordedCall = (String, String, Option<Value>);

/// A stub connector runtime: answers runs, refuses the id `ghost` the way
/// the real runtime refuses an uninstalled connector.
#[derive(Clone, Default)]
struct StubConnectors {
    calls: Arc<std::sync::Mutex<Vec<RecordedCall>>>,
}

impl crate::service::ConnectorRuntimeHost for StubConnectors {
    fn run(
        &self,
        id: String,
        version: String,
        input: Option<Value>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>> {
        let calls = Arc::clone(&self.calls);
        Box::pin(async move {
            calls
                .lock()
                .expect("calls lock")
                .push((id.clone(), version.clone(), input));
            if id == "ghost" {
                return Err("connector \"ghost\" is not installed".to_string());
            }
            Ok(json!({ "ran": id, "version": version }))
        })
    }
}

fn run_params(id: &str, version: &str) -> MgmtParamsWire {
    MgmtParamsWire {
        connector_id: Some(id.to_string()),
        connector_version: Some(version.to_string()),
        ..MgmtParamsWire::default()
    }
}

/// Pair two services and wire the stub runtime on the target.
async fn paired_with_stub() -> (ServiceFixture, ServiceFixture, StubConnectors) {
    let fixture_a = service_fixture();
    let fixture_b = service_fixture();
    let state_a = fixture_a.state.clone();
    let state_b = fixture_b.state.clone();
    init_device(&state_a, &fixture_a.dir).await;
    init_device(&state_b, &fixture_b.dir).await;
    for (state, device_id, name) in [
        (&state_a, "device-a", "Device A"),
        (&state_b, "device-b", "Device B"),
    ] {
        handle_request(
            state,
            Request::StartSync(secret_iroh_params(device_id, name)),
        )
        .await
        .expect("start iroh sync with the mgmt secret");
    }
    let ticket = ticket_of(&state_a).await;
    let reply = handle_request(
        &state_b,
        Request::ConnectWithPairingCode {
            pairing_code: ticket,
            bind: SyncBind::Loopback,
        },
    )
    .await
    .expect("connect_with_pairing_code must not fail while consent is pending");
    assert_eq!(reply["status"].as_str(), Some("pending"));
    wait_until("A sees B's consent request", async || {
        pending_request(&snapshot(&state_a).await, "device-b").is_some()
    })
    .await;
    handle_request(
        &state_a,
        Request::AcceptPairing {
            device_id: "device-b".into(),
        },
    )
    .await
    .expect("accept existing Iroh peer");
    wait_until("both devices online", async || {
        peer_online(&snapshot(&state_a).await, "device-b")
            && peer_online(&snapshot(&state_b).await, "device-a")
    })
    .await;
    wait_until("registry admission ready both ways", async || {
        registry_ready_for(&state_a, "device-b").await
            && registry_ready_for(&state_b, "device-a").await
    })
    .await;
    let stub = StubConnectors::default();
    *state_b
        .connectors
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(stub.clone()));
    (fixture_a, fixture_b, stub)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_connector_run_executes_on_the_target_and_repeats() {
    let (fixture_a, fixture_b, stub) = paired_with_stub().await;
    let state_a = fixture_a.state.clone();
    let state_b = fixture_b.state.clone();

    let run = |id: &str, version: &str| Request::NodeOp {
        node: "device-b".to_string(),
        op: "connectors.run".to_string(),
        params: run_params(id, version),
    };

    // The origin's request executes on the target through the host-wired
    // runtime and the result payload returns to the origin.
    let first = handle_request(&state_a, run("hello", "0.1.0"))
        .await
        .expect("run envelope");
    assert_eq!(first["ok"], json!(true), "{first}");
    assert_eq!(
        first["payload"],
        json!({ "ran": "hello", "version": "0.1.0" }),
        "{first}"
    );
    assert_eq!(
        stub.calls.lock().expect("calls lock").as_slice(),
        &[("hello".to_string(), "0.1.0".to_string(), None)]
    );

    // A repeat run re-executes (a fresh request id, not the idempotency
    // cache) and answers again.
    let second = handle_request(&state_a, run("hello", "0.1.0"))
        .await
        .expect("repeat run envelope");
    assert_eq!(second["ok"], json!(true), "{second}");
    assert_eq!(stub.calls.lock().expect("calls lock").len(), 2);

    handle_request(&state_a, Request::StopSync).await.unwrap();
    handle_request(&state_b, Request::StopSync).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_connector_run_refusals_fail_closed() {
    let (fixture_a, fixture_b, stub) = paired_with_stub().await;
    let state_a = fixture_a.state.clone();
    let state_b = fixture_b.state.clone();

    // The target's refusal detail rides back next to the stable code, so
    // the origin can say why instead of a bare target_error.
    let refused = handle_request(
        &state_a,
        Request::NodeOp {
            node: "device-b".to_string(),
            op: "connectors.run".to_string(),
            params: run_params("ghost", "0.1.0"),
        },
    )
    .await
    .expect("refusal envelope");
    assert_eq!(refused["ok"], json!(false), "{refused}");
    assert_eq!(refused["error"], json!("target_error"), "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .is_some_and(|message| message.contains("not installed")),
        "the target's refusal detail must reach the origin: {refused}"
    );

    // A stranger target fails closed at the origin precheck — no frame is
    // sent, no execution happens anywhere.
    let stranger = handle_request(
        &state_a,
        Request::NodeOp {
            node: "device-c".to_string(),
            op: "connectors.run".to_string(),
            params: run_params("hello", "0.1.0"),
        },
    )
    .await
    .expect("stranger envelope");
    assert_eq!(stranger["ok"], json!(false), "{stranger}");
    assert_eq!(stranger["error"], json!("peer_offline"), "{stranger}");

    // Parameters outside the operation matrix are refused origin-side
    // before any frame is sent.
    let bad_params = handle_request(
        &state_a,
        Request::NodeOp {
            node: "device-b".to_string(),
            op: "connectors.run".to_string(),
            params: MgmtParamsWire {
                connector_id: Some("hello".to_string()),
                ..MgmtParamsWire::default()
            },
        },
    )
    .await
    .expect("bad params envelope");
    assert_eq!(bad_params["ok"], json!(false), "{bad_params}");
    assert_eq!(bad_params["error"], json!("bad_request"), "{bad_params}");

    // None of the refusals reached the target's runtime.
    assert_eq!(
        stub.calls.lock().expect("calls lock").as_slice(),
        &[("ghost".to_string(), "0.1.0".to_string(), None)]
    );

    handle_request(&state_a, Request::StopSync).await.unwrap();
    handle_request(&state_b, Request::StopSync).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_connector_run_relays_input_verbatim_and_refuses_over_limit() {
    let (fixture_a, fixture_b, stub) = paired_with_stub().await;
    let state_a = fixture_a.state.clone();
    let state_b = fixture_b.state.clone();

    let run_with = |input: Value| Request::NodeOp {
        node: "device-b".to_string(),
        op: "connectors.run".to_string(),
        params: MgmtParamsWire {
            input: Some(input),
            ..run_params("hello", "0.1.0")
        },
    };

    // A well-formed data input crosses the channel and reaches the target's
    // runtime verbatim — data text only, relayed exactly as sent.
    let input = json!({ "fileName": "workouts.csv", "text": "activity,durationSec\nrun,1500\n" });
    let answered = handle_request(&state_a, run_with(input.clone()))
        .await
        .expect("run envelope");
    assert_eq!(answered["ok"], json!(true), "{answered}");
    assert_eq!(
        stub.calls.lock().expect("calls lock").as_slice(),
        &[("hello".to_string(), "0.1.0".to_string(), Some(input))]
    );

    // Over the 1 MiB text limit the origin refuses fail-fast with
    // bad_request — no frame is sent, the target's runtime never sees it.
    let over_limit = json!({
        "fileName": "big.csv",
        "text": "x".repeat(
            ::domain::sync_contracts::wire::CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES + 1
        )
    });
    let refused = handle_request(&state_a, run_with(over_limit))
        .await
        .expect("over-limit envelope");
    assert_eq!(refused["ok"], json!(false), "{refused}");
    assert_eq!(refused["error"], json!("bad_request"), "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .is_some_and(|message| message.contains("1 MiB limit")),
        "the refusal names the limit: {refused}"
    );

    // A malformed input shape is refused the same way.
    let malformed = handle_request(&state_a, run_with(json!({"fileName": "a.csv", "text": 42})))
        .await
        .expect("malformed envelope");
    assert_eq!(malformed["ok"], json!(false), "{malformed}");
    assert_eq!(malformed["error"], json!("bad_request"), "{malformed}");

    // None of the refusals reached the target's runtime.
    assert_eq!(stub.calls.lock().expect("calls lock").len(), 1);

    handle_request(&state_a, Request::StopSync).await.unwrap();
    handle_request(&state_b, Request::StopSync).await.unwrap();
}
