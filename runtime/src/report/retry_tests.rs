//! MNDS-36: повтор отправки отчёта живёт отдельным файлом — `tests.rs` уже
//! у предела размера (`scripts/check-source-size.mjs`, 500 строк).

use super::*;

use httpmock::MockServer;

/// MNDS-36: серверный отказ (502 create_failed) повторяется один раз —
/// приёмник на холодном старте отвечает 502, хотя сам жив.
#[tokio::test]
async fn server_error_is_retried_once() {
    let server = MockServer::start_async().await;
    let mock = server
        .mock_async(|when, then| {
            when.method(httpmock::Method::POST).path("/ingest");
            then.status(502).json_body(json!({
                "ok": false,
                "error": "create_failed",
                "detail": "Error: linear: 403",
            }));
        })
        .await;

    let error = post(
        &engine_base::http::client(),
        &format!("{}/ingest", server.base_url()),
        &json!({ "app": "mundus" }),
    )
    .await
    .unwrap_err();

    mock.assert_calls_async(2).await;
    assert!(
        error.contains("linear: 403"),
        "detail не дошёл до текста: {error}"
    );
    assert!(error.contains("502"), "текст: {error}");
}

/// Клиентский отказ (429) не повторяется: смысл в паузе есть только у 5xx.
#[tokio::test]
async fn client_error_is_not_retried() {
    let server = MockServer::start_async().await;
    let mock = server
        .mock_async(|when, then| {
            when.method(httpmock::Method::POST).path("/ingest");
            then.status(429)
                .json_body(json!({ "ok": false, "error": "rate limited" }));
        })
        .await;

    let error = post(
        &engine_base::http::client(),
        &format!("{}/ingest", server.base_url()),
        &json!({ "app": "mundus" }),
    )
    .await
    .unwrap_err();

    mock.assert_calls_async(1).await;
    assert!(error.contains("rate limited"), "текст: {error}");
}
