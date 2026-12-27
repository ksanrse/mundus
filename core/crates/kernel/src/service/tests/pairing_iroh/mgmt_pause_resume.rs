use super::*;
use ::domain::sync_contracts::wire::MgmtParamsWire;

/// The mgmt_v1 capability is only negotiated on HMAC-authenticated offers,
/// so both endpoints run with a shared auth secret — the same arrangement
/// the headless mgmt acceptance harness uses (MUNDUS_AUTH_SECRET).
const MGMT_TEST_SECRET: &str = "mgmt-pause-resume-test-secret";

fn secret_iroh_params(device_id: &str, name: &str, ticket: Option<String>) -> StartSyncParams {
    StartSyncParams {
        auth_secret: Some(MGMT_TEST_SECRET.to_string()),
        ..iroh_params(device_id, name, ticket)
    }
}

/// Owner requirement (ops contract follow-up): remote `sync.pause` must
/// freeze the target's data plane while keeping the iroh endpoint, peer
/// session and management channel alive, and `sync.resume` must restore data
/// flow on the same session. This proves it end-to-end between two fully
/// paired services over iroh loopback: management ops keep answering while
/// paused, data frames stop landing, and the resume vector exchange catches
/// the paused node up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_pause_preserves_management_and_resume_restores_data_flow() {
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
            Request::StartSync(secret_iroh_params(device_id, name, None)),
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

    let node_op = |op: &str| Request::NodeOp {
        node: "device-b".to_string(),
        op: op.to_string(),
        params: MgmtParamsWire::default(),
    };
    let object_present = |state: &Arc<ServiceState>, id: &'static str| {
        let state = state.clone();
        async move {
            !handle_request(&state, Request::GetObject { id: id.into() })
                .await
                .expect("read object through Engine")
                .is_null()
        }
    };

    // Baseline: data flows A -> B over the paired session.
    handle_request(&state_a, note_write("baseline-note"))
        .await
        .expect("commit baseline note");
    wait_until("B receives the baseline note", async || {
        object_present(&state_b, "baseline-note").await
    })
    .await;

    // Remote pause through the management channel.
    let paused = handle_request(&state_a, node_op("sync.pause"))
        .await
        .expect("pause envelope");
    assert_eq!(paused["ok"], json!(true), "{paused}");
    assert_eq!(paused["payload"], json!({ "paused": true }));

    // The management channel survives on the same session: status answers
    // and reports the pause.
    let status = handle_request(&state_a, node_op("status"))
        .await
        .expect("status envelope");
    assert_eq!(status["ok"], json!(true), "{status}");
    assert_eq!(status["status"]["paused"], json!(true), "{status}");
    assert_eq!(status["status"]["running"], json!(true), "{status}");

    // The data plane is frozen: A's new note must not reach B while paused.
    handle_request(&state_a, note_write("paused-note"))
        .await
        .expect("commit note while B is paused");
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert!(
        !object_present(&state_b, "paused-note").await,
        "a paused target must not apply data-plane frames"
    );

    // Resume over the same management channel.
    let resumed = handle_request(&state_a, node_op("sync.resume"))
        .await
        .expect("resume envelope");
    assert_eq!(resumed["ok"], json!(true), "{resumed}");
    assert_eq!(resumed["payload"], json!({ "resumed": true }));

    // Data flow is restored: the resume version-vector exchange pulls the
    // note B missed while paused.
    wait_until(
        "B catches up on the note written during the pause",
        async || object_present(&state_b, "paused-note").await,
    )
    .await;

    // Live push works again in the opposite direction too.
    handle_request(&state_b, note_write("resumed-note"))
        .await
        .expect("commit note after resume");
    wait_until("A receives B's post-resume note", async || {
        object_present(&state_a, "resumed-note").await
    })
    .await;

    // Status reports the data plane running again (the paused key is
    // omitted from the wire while false).
    let status = handle_request(&state_a, node_op("status"))
        .await
        .expect("status envelope");
    assert_eq!(status["ok"], json!(true), "{status}");
    assert_ne!(status["status"]["paused"], json!(true), "{status}");

    handle_request(&state_a, Request::StopSync).await.unwrap();
    handle_request(&state_b, Request::StopSync).await.unwrap();
}
