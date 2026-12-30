use super::*;

#[tokio::test]
async fn set_sync_kv_request_uses_interactive_db_command() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    initialize_test_database(&state, fixture.db_path().to_string_lossy().into_owned())
        .await
        .unwrap();

    let request: Request = serde_json::from_value(json!({
        "operation": "kv.set",
        "key": "test.local-setting",
        "value": "enabled"
    }))
    .unwrap();
    assert_eq!(handle_request(&state, request).await.unwrap(), json!(true));

    let stored = handle_request(
        &state,
        Request::GetSyncKv {
            key: "test.local-setting".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(stored, json!("enabled"));
}

#[tokio::test]
async fn files_cleanup_keeps_a_fresh_upload_and_counts_it_as_waiting() {
    let fixture = service_fixture();
    let state = fixture.state.clone();
    let db_path = fixture.db_path().to_string_lossy().into_owned();
    initialize_test_database(&state, db_path.clone())
        .await
        .unwrap();
    let files =
        ::store::content_files::ContentFiles::beside_database(&db_path).expect("file store");
    let mut pending = files.begin().unwrap();
    pending.write(b"abc").unwrap();
    let hash = pending.commit().unwrap().hash;

    let request: Request = serde_json::from_value(json!({ "operation": "files.cleanup" })).unwrap();
    let report = handle_request(&state, request).await.unwrap();

    assert_eq!(report, json!({ "removed": 0, "waiting": 1 }));
    assert!(files.path(&hash).exists());
}
