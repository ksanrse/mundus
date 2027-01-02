use std::io::{Read, Write};
use std::net::TcpListener;

use serde_json::json;

use super::*;

#[test]
fn grs_mapping_uses_home_country_and_current_site() {
    assert_eq!(DR1_COUNTRIES.split(',').count(), 1);
    assert_eq!(DR2_COUNTRIES.split(',').count(), 143);
    assert_eq!(DR3_COUNTRIES.split(',').count(), 50);
    assert_eq!(DR4_COUNTRIES.split(',').count(), 1);
    for excluded in ["US", "CA", "AQ", "AS", "AX", "BQ"] {
        assert_eq!(data_origin_for_country(excluded), None);
    }
    let home = json!({
        "resultCode": 0,
        "nationalCode": "FR",
        "srvNationalCode": "RU",
        "useSrvNationalCode": false,
        "currentSiteId": 7
    });
    assert_eq!(
        routing_from_home_country(&home).expect("DR3"),
        (DATA_ORIGIN_DR3.to_owned(), 7)
    );
    let mut missing_site = home.clone();
    missing_site["currentSiteId"] = json!(0);
    assert!(routing_from_home_country(&missing_site).is_err());

    let service_country = json!({
        "resultCode": 0,
        "nationalCode": "FR",
        "srvNationalCode": "RU",
        "useSrvNationalCode": true,
        "currentSiteId": 7
    });
    assert_eq!(
        routing_from_home_country(&service_country).expect("DR4"),
        (DATA_ORIGIN_DR4.to_owned(), 7)
    );
}

#[test]
fn callback_and_session_validation_rules() {
    let pending = json!({ "state": "expected", "expires": 200, "exchanging": false });
    assert_eq!(
        callback_code(
            "hms://redirect_url?state=expected&code=a%2Bb%3D",
            &pending,
            100
        )
        .expect("valid callback"),
        "a+b="
    );
    for bad in [
        "hms://redirect_url?state=wrong&code=a",
        "hms://redirect_url?state=expected&code=a&code=b",
        "https://redirect_url?state=expected&code=a",
        "hms://redirect_url?state=expected&error=denied",
    ] {
        assert!(callback_code(bad, &pending, 100).is_err(), "{bad}");
    }
    assert!(callback_code("hms://redirect_url?state=expected&code=a", &pending, 200).is_err());
    let good = json!({
        "resultCode": 0,
        "uid": "u",
        "accessToken": "a",
        "refreshToken": "r",
        "accessTokenExpireTime": 200
    });
    assert!(validate_session(&good, 100).is_ok());
    assert!(validate_session(&good, 200).is_err());
}

#[tokio::test]
async fn refresh_rotates_and_recovers_from_journal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let old = json!({
        "resultCode": 0,
        "uid": "u-1",
        "accessToken": "old-tok",
        "refreshToken": "r-1",
        "accessTokenExpireTime": 1,
        "routing_verified": true,
        "data_origin": DATA_ORIGIN_DR3,
        "site_id": 7
    });
    let updated = json!({
        "resultCode": 0,
        "uid": "u-1",
        "accessToken": "new-tok",
        "refreshToken": "r-2",
        "accessTokenExpireTime": now_ms() + 3_600_000,
    });
    write_secret_json(
        &session_path(dir.path()),
        &json!({
            "id": CONNECTOR_ID,
            "kind": "huawei_oauth",
            "account": account_key("u-1"),
            "session": old,
        }),
    )
    .expect("write initial session");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let body = updated.to_string();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("accept");
        let mut buf = [0_u8; 4096];
        let _ = socket.read(&mut buf);
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).expect("write");
    });

    let first = refresh_at(dir.path(), &url).await.expect("rotated");
    server.join().expect("server");
    assert_eq!(first.access_token, "new-tok");
    assert_eq!(first.data_origin, DATA_ORIGIN_DR3);
    assert_eq!(first.site_id, 7);

    // Server is gone: next call uses persisted fresh session without network.
    let second = refresh_at(dir.path(), &url).await.expect("cached");
    assert_eq!(second.access_token, "new-tok");

    // Status exposes non-secret routing only, never tokens.
    let info = status_info(dir.path());
    assert_eq!(info["connected"], true);
    assert_eq!(info["dataOrigin"], DATA_ORIGIN_DR3);
    assert_eq!(info["siteId"], 7);
    assert!(!info.to_string().contains("new-tok"));
    assert!(!info.to_string().contains("r-2"));
}
