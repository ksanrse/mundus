use super::*;
use ::store::content_files::{ContentFiles, ContentHash};

fn files(dir: &crate::test_support::TestTempDir) -> ContentFiles {
    ContentFiles::beside_database(dir.path().join("ark.db").as_path()).expect("file store")
}

fn put(dir: &crate::test_support::TestTempDir, bytes: &[u8]) -> ContentHash {
    let mut file = files(dir).begin().unwrap();
    file.write(bytes).unwrap();
    file.commit().unwrap().hash
}

async fn note_with_image(state: &Arc<ServiceState>, id: &str, device: &str, hash: &ContentHash) {
    let mut request = note_write(id);
    if let Request::UpsertObject {
        object, device_id, ..
    } = &mut request
    {
        object.content_json = json!({"type": "doc", "content": [
            {"type": "image", "attrs": {"src": format!("mundus://image/{hash}")}}
        ]});
        *device_id = Some(device.to_string());
    }
    handle_request(state, request).await.unwrap();
}

/// The production path: paired Engines over iroh, objects written through the
/// Engine, files fetched by the receiving side.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paired_devices_exchange_the_files_their_notes_reference() {
    let (fixture_a, fixture_b, _ticket) = pending_pairing().await;
    let state_a = fixture_a.state.clone();
    let state_b = fixture_b.state.clone();
    handle_request(
        &state_a,
        Request::AcceptPairing {
            device_id: "device-b".to_string(),
        },
    )
    .await
    .unwrap();
    wait_until("registry session is ready both ways", async || {
        registry_ready_for(&state_a, "device-b").await
            && registry_ready_for(&state_b, "device-a").await
    })
    .await;

    let from_a = put(&fixture_a.dir, &vec![7u8; 700_000]);
    let from_b = put(&fixture_b.dir, b"a small picture");
    note_with_image(&state_a, "note-from-a", "device-a", &from_a).await;
    note_with_image(&state_b, "note-from-b", "device-b", &from_b).await;

    wait_until("each device has the other's file", async || {
        files(&fixture_b.dir).path(&from_a).exists() && files(&fixture_a.dir).path(&from_b).exists()
    })
    .await;
    assert_eq!(
        std::fs::read(files(&fixture_b.dir).path(&from_a)).unwrap(),
        vec![7u8; 700_000]
    );

    handle_request(&state_a, Request::StopSync).await.unwrap();
    handle_request(&state_b, Request::StopSync).await.unwrap();
}
