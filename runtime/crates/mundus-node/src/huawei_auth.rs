//! Huawei Health OAuth login, GRS routing discovery, and crash-safe session refresh.
//!
//! Sessions are stored owner-only (`0600`) under `<data-dir>/connectors/huawei-health.json`
//! and never leave the Engine/Node boundary: UI and connector JS receive only non-secret
//! metadata (`connected`, `account`, `dataOrigin`, `siteId`).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use engine_base::lock_file::{read_owner_only_json, write_owner_only_json};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

pub const CONNECTOR_ID: &str = "huawei-health";
pub const APP_ID: &str = "10414141";
pub const COMPLETION_URL: &str = "hms://redirect_url";
pub const HEALTH_VERSION: &str = "and_health_16.1.6.320";

const AUTHORIZE_URL: &str = "https://oauth-login.cloud.huawei.com/oauth2/v3/authorize";
const SESSION_ORIGIN: &str = "https://healthsession-drru.things.dbankcloud.ru";
const COMMON_ORIGIN: &str = "https://healthcommon-drru.things.dbankcloud.ru";

pub const DATA_ORIGIN_DR1: &str = "healthdata.dbankcloud.cn";
pub const DATA_ORIGIN_DR2: &str = "sportdata-dra.things.dbankcloud.com";
pub const DATA_ORIGIN_DR3: &str = "sportdata-dre.things.dbankcloud.com";
pub const DATA_ORIGIN_DR4: &str = "sportdata-drru.things.dbankcloud.ru";
pub const DATA_ORIGINS: &[&str] = &[
    DATA_ORIGIN_DR1,
    DATA_ORIGIN_DR2,
    DATA_ORIGIN_DR3,
    DATA_ORIGIN_DR4,
];

const DR1_COUNTRIES: &str = "CN";
const DR2_COUNTRIES: &str = "AE,AF,AG,AI,AM,AO,AR,AW,AZ,BB,BD,BF,BH,BI,BJ,BN,BO,BR,BS,BW,BY,BZ,CD,CF,CG,CI,CK,CL,CM,CO,CR,CU,CV,DJ,DO,DZ,EC,EG,ER,ET,FJ,GA,GD,GE,GF,GH,GM,GN,GP,GQ,GT,GW,GY,HK,HN,HT,ID,IN,IQ,JM,JO,JP,KE,KG,KH,KM,KR,KW,KY,KZ,LA,LB,LC,LK,LR,LS,LY,MA,MG,ML,MM,MN,MQ,MR,MS,MU,MV,MW,MX,MY,MZ,NA,NE,NG,NI,NP,NR,OM,PA,PE,PF,PG,PH,PK,PR,PS,PY,QA,RE,RW,SA,SB,SC,SD,SG,SL,SN,SO,SR,ST,SV,SY,SZ,TD,TG,TH,TJ,TN,TO,TT,TZ,TW,UG,UY,UZ,VE,VG,VN,YE,YT,ZA,ZM,ZW";
const DR3_COUNTRIES: &str = "AD,AL,AN,AT,AU,BA,BE,BG,CH,CY,CZ,DE,DK,EE,ES,FI,FO,FR,GB,GI,GL,GR,HR,HU,IE,IS,IT,LI,LT,LU,LV,MC,MD,ME,MK,MT,NL,NO,NZ,PL,PT,RO,RS,SE,SI,SK,SM,TR,UA,VA";
const DR4_COUNTRIES: &str = "RU";

const LOGIN_TTL_MS: u64 = 5 * 60_000;
const REFRESH_MARGIN_MS: u64 = 60_000;
const MAX_SESSION_BODY_BYTES: usize = 65_536;

static AUTH_LOCK: Mutex<()> = Mutex::const_new(());

/// Verified live session ready for brokered Huawei Health requests.
#[derive(Clone, Debug)]
pub struct VerifiedSession {
    pub account: String,
    pub uid: String,
    pub access_token: String,
    pub data_origin: String,
    pub site_id: u32,
}

fn session_path(data_dir: &Path) -> PathBuf {
    data_dir.join("connectors").join("huawei-health.json")
}
fn pending_path(data_dir: &Path) -> PathBuf {
    data_dir
        .join("connectors")
        .join("huawei-health.pending.json")
}
fn refresh_journal_path(data_dir: &Path) -> PathBuf {
    data_dir
        .join("connectors")
        .join("huawei-health.refresh.json")
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn write_secret_json(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    write_owner_only_json(path, value).map_err(|e| format!("write {}: {e}", path.display()))
}

fn read_secret_json(path: &Path) -> Option<Value> {
    read_owner_only_json::<Value>(path).ok()
}

pub fn data_origin_for_country(country: &str) -> Option<&'static str> {
    [
        (DR1_COUNTRIES, DATA_ORIGIN_DR1),
        (DR2_COUNTRIES, DATA_ORIGIN_DR2),
        (DR3_COUNTRIES, DATA_ORIGIN_DR3),
        (DR4_COUNTRIES, DATA_ORIGIN_DR4),
    ]
    .into_iter()
    .find_map(|(countries, origin)| {
        countries
            .split(',')
            .any(|code| code == country)
            .then_some(origin)
    })
}

pub fn routing_from_home_country(value: &Value) -> Result<(String, u32), String> {
    if value["resultCode"] != 0 {
        return Err(format!("homeCountryInfo failed: {}", value["resultCode"]));
    }
    let use_srv = value["useSrvNationalCode"]
        .as_bool()
        .ok_or("homeCountryInfo missing useSrvNationalCode")?;
    let field = if use_srv {
        "srvNationalCode"
    } else {
        "nationalCode"
    };
    let country = value[field]
        .as_str()
        .ok_or("homeCountryInfo missing country code")?;
    if country.len() != 2 || !country.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(format!("invalid Huawei country code: {country:?}"));
    }
    let origin = data_origin_for_country(country)
        .ok_or_else(|| format!("unsupported Huawei Health country: {country}"))?;
    let site_id = value["currentSiteId"]
        .as_u64()
        .filter(|site| *site > 0 && *site <= u32::MAX as u64)
        .ok_or("homeCountryInfo missing valid currentSiteId")? as u32;
    Ok((origin.to_owned(), site_id))
}

fn routing_from_session(value: &Value) -> Result<(String, u32), String> {
    if value["routing_verified"] != true {
        return Err("Huawei session routing is not verified".into());
    }
    let origin = value["data_origin"]
        .as_str()
        .ok_or("Huawei session missing data_origin")?;
    if !DATA_ORIGINS.contains(&origin) {
        return Err(format!("invalid Huawei data_origin: {origin:?}"));
    }
    let site_id = value["site_id"]
        .as_u64()
        .filter(|site| *site > 0 && *site <= u32::MAX as u64)
        .ok_or("Huawei session missing valid site_id")? as u32;
    Ok((origin.to_owned(), site_id))
}

fn attach_routing(value: &mut Value, routing: &(String, u32)) {
    value["routing_verified"] = Value::Bool(true);
    value["data_origin"] = Value::String(routing.0.clone());
    value["site_id"] = Value::from(routing.1);
}

pub fn validate_session(value: &Value, now: u64) -> Result<(), String> {
    if value["resultCode"] != 0 {
        return Err(format!("Huawei session resultCode {}", value["resultCode"]));
    }
    if value["accessTokenExpireTime"]
        .as_u64()
        .is_none_or(|expiry| expiry <= now)
    {
        return Err("Huawei access token is expired".into());
    }
    for field in ["uid", "accessToken", "refreshToken"] {
        let valid = value[field]
            .as_str()
            .is_some_and(|v| !v.is_empty() && v.len() <= 8192 && !v.chars().any(char::is_control));
        if !valid {
            return Err(format!("Huawei session missing valid {field}"));
        }
    }
    Ok(())
}

pub fn account_key(uid: &str) -> String {
    format!("{:x}", Sha256::digest(format!("huawei-health:{uid}")))
}

pub fn callback_code(callback: &str, pending: &Value, now: u64) -> Result<String, String> {
    if callback.len() > 16_384 {
        return Err("callback URL is too long".into());
    }
    if pending["expires"]
        .as_u64()
        .is_none_or(|expires| now >= expires)
    {
        return Err("Huawei login attempt expired; start login again".into());
    }
    if pending["exchanging"] != false {
        return Err("Huawei login attempt is already being exchanged".into());
    }
    let url =
        reqwest::Url::parse(callback.trim()).map_err(|e| format!("invalid callback URL: {e}"))?;
    if url.scheme() != "hms"
        || url.host_str() != Some("redirect_url")
        || !url.path().is_empty()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.fragment().is_some()
    {
        return Err("callback URL must be hms://redirect_url?...".into());
    }
    let pairs: Vec<_> = url.query_pairs().collect();
    if pairs.len() != 2
        || pairs.iter().filter(|(k, _)| k == "state").count() != 1
        || pairs.iter().filter(|(k, _)| k == "code").count() != 1
    {
        return Err("callback URL must contain exact state and code parameters".into());
    }
    let expected_state = pending["state"].as_str().ok_or("missing pending state")?;
    if !pairs
        .iter()
        .any(|(k, v)| k == "state" && v == expected_state)
    {
        return Err("callback state mismatch".into());
    }
    pairs
        .into_iter()
        .find(|(k, v)| k == "code" && !v.is_empty())
        .map(|(_, v)| v.into_owned())
        .ok_or_else(|| "callback missing authorization code".into())
}

/// Start a Huawei Health OAuth login: writes expiring pending state and returns `{ authUrl, completionUrl }`.
pub async fn begin_login(data_dir: &Path) -> Result<Value, String> {
    let _guard = AUTH_LOCK.lock().await;
    let state = uuid::Uuid::new_v4().to_string();
    let pending = json!({
        "state": state,
        "expires": now_ms().saturating_add(LOGIN_TTL_MS),
        "exchanging": false,
    });
    write_secret_json(&pending_path(data_dir), &pending)?;
    let mut url = reqwest::Url::parse(AUTHORIZE_URL)
        .map_err(|e| format!("authorize URL parse failed: {e}"))?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", APP_ID),
        ("redirect_uri", COMPLETION_URL),
        ("response_type", "code"),
        ("access_type", "offline"),
        ("display", "touch"),
        (
            "scope",
            "openid https://www.huawei.com/auth/account/base.profile",
        ),
        ("state", &state),
        ("nonce", &uuid::Uuid::new_v4().to_string()),
    ]);
    Ok(json!({
        "id": CONNECTOR_ID,
        "authUrl": url.to_string(),
        "completionUrl": COMPLETION_URL,
    }))
}

/// Exchange an intercepted `hms://redirect_url?...` callback into a verified session.
pub async fn complete_login(data_dir: &Path, callback_url: &str) -> Result<Value, String> {
    let (code, expected_state) = {
        let _guard = AUTH_LOCK.lock().await;
        let path = pending_path(data_dir);
        let mut pending =
            read_secret_json(&path).ok_or("no active Huawei login attempt; press sign in first")?;
        let code = callback_code(callback_url, &pending, now_ms())?;
        pending["exchanging"] = Value::Bool(true);
        write_secret_json(&path, &pending)?;
        let state = pending["state"]
            .as_str()
            .ok_or("missing pending state")?
            .to_owned();
        (code, state)
    };
    let obtain_url = format!("{SESSION_ORIGIN}/commonAbility/userAccessToken/obtain");
    let mut session = post_session(
        &obtain_url,
        &json!({ "authorizationCode": code, "appId": APP_ID }),
        None,
    )
    .await?;
    validate_session(&session, now_ms())?;
    let routing = discover_routing(&session).await?;
    attach_routing(&mut session, &routing);
    let uid = session["uid"]
        .as_str()
        .ok_or("Huawei session missing uid")?
        .to_owned();
    let account = account_key(&uid);

    let _guard = AUTH_LOCK.lock().await;
    let p_path = pending_path(data_dir);
    let still_valid = read_secret_json(&p_path).is_some_and(|p| {
        p["state"].as_str() == Some(expected_state.as_str()) && p["exchanging"] == true
    });
    if !still_valid {
        return Err("Huawei login was cancelled or superseded".into());
    }
    let stored = json!({
        "id": CONNECTOR_ID,
        "kind": "huawei_oauth",
        "account": account,
        "session": session,
    });
    write_secret_json(&session_path(data_dir), &stored)?;
    let _ = fs::remove_file(&p_path);
    let _ = fs::remove_file(refresh_journal_path(data_dir));
    Ok(json!({
        "id": CONNECTOR_ID,
        "connected": true,
        "kind": "huawei_oauth",
        "account": account,
        "dataOrigin": routing.0,
        "siteId": routing.1,
    }))
}

pub async fn cancel_login(data_dir: &Path) -> Result<Value, String> {
    let _guard = AUTH_LOCK.lock().await;
    let _ = fs::remove_file(pending_path(data_dir));
    Ok(json!({ "id": CONNECTOR_ID, "cancelled": true }))
}

pub fn clear_auxiliary_files(data_dir: &Path) {
    let _ = fs::remove_file(pending_path(data_dir));
    let _ = fs::remove_file(refresh_journal_path(data_dir));
}

/// Non-secret account/routing metadata for UI and connector SDK.
pub fn status_info(data_dir: &Path) -> Value {
    let Some(stored) = read_secret_json(&session_path(data_dir)) else {
        return json!({ "id": CONNECTOR_ID, "connected": false });
    };
    let Some(session) = stored.get("session") else {
        return json!({ "id": CONNECTOR_ID, "connected": false });
    };
    if validate_session(session, 0).is_err() {
        return json!({ "id": CONNECTOR_ID, "connected": false });
    }
    let Ok((data_origin, site_id)) = routing_from_session(session) else {
        return json!({ "id": CONNECTOR_ID, "connected": false });
    };
    let account = stored["account"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| session["uid"].as_str().map(account_key))
        .unwrap_or_default();
    json!({
        "id": CONNECTOR_ID,
        "connected": true,
        "kind": "huawei_oauth",
        "account": account,
        "dataOrigin": data_origin,
        "siteId": site_id,
    })
}

/// Reload the stored Huawei session, rotating tokens if near expiry.
pub async fn session_for_request(data_dir: &Path) -> Result<VerifiedSession, String> {
    let url = format!("{COMMON_ORIGIN}/commonAbility/userAccessToken/refresh");
    refresh_at(data_dir, &url).await
}

pub(crate) async fn refresh_at(data_dir: &Path, url: &str) -> Result<VerifiedSession, String> {
    let _guard = AUTH_LOCK.lock().await;
    let s_path = session_path(data_dir);
    let j_path = refresh_journal_path(data_dir);
    let mut stored = read_secret_json(&s_path).ok_or("Huawei Health account is not connected")?;
    let mut current = stored
        .get("session")
        .cloned()
        .ok_or("Huawei Health session file has no session object")?;
    validate_session(&current, 0)?;
    let routing = routing_from_session(&current)?;

    if let Some(recovery) = read_secret_json(&j_path) {
        if recovery["source"] == current["refreshToken"] {
            let recovered = &recovery["session"];
            if validate_session(recovered, 0).is_ok() && recovered["uid"] == current["uid"] {
                let mut next = recovered.clone();
                attach_routing(&mut next, &routing);
                stored["session"] = next.clone();
                write_secret_json(&s_path, &stored)?;
                current = next;
            }
        }
        let _ = fs::remove_file(&j_path);
    }

    if current["accessTokenExpireTime"].as_u64().unwrap_or(0)
        <= now_ms().saturating_add(REFRESH_MARGIN_MS)
    {
        let mut updated = post_session(
            url,
            &json!({ "refreshToken": current["refreshToken"], "appId": APP_ID }),
            current["uid"].as_str(),
        )
        .await?;
        validate_session(&updated, now_ms())?;
        if updated["uid"] != current["uid"] {
            return Err("Huawei token refresh changed account uid".into());
        }
        attach_routing(&mut updated, &routing);
        let journal = json!({ "source": current["refreshToken"], "session": updated });
        write_secret_json(&j_path, &journal)?;
        stored["session"] = updated.clone();
        write_secret_json(&s_path, &stored)?;
        let _ = fs::remove_file(&j_path);
        current = updated;
    }

    let uid = current["uid"].as_str().ok_or("missing uid")?.to_owned();
    let access_token = current["accessToken"]
        .as_str()
        .ok_or("missing accessToken")?
        .to_owned();
    let account = stored["account"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| account_key(&uid));
    Ok(VerifiedSession {
        account,
        uid,
        access_token,
        data_origin: routing.0,
        site_id: routing.1,
    })
}

async fn post_session(url: &str, body: &Value, uid: Option<&str>) -> Result<Value, String> {
    let client = crate::huawei_http::auth_http_client()?;
    let mut request = client
        .post(url)
        .header("x-ts", now_ms().to_string())
        .header("x-version", HEALTH_VERSION)
        .json(body);
    if let Some(uid) = uid {
        request = request.header("x-huid", uid);
    }
    let response = request
        .send()
        .await
        .map_err(|e| format!("Huawei session request failed: {e}"))?;
    read_small_json(response).await
}

async fn discover_routing(session: &Value) -> Result<(String, u32), String> {
    let uid = session["uid"].as_str().ok_or("missing uid")?;
    let token = session["accessToken"]
        .as_str()
        .ok_or("missing accessToken")?;
    let client = crate::huawei_http::auth_http_client()?;
    let response = client
        .get(format!(
            "{COMMON_ORIGIN}/sessionService/v1/user/homeCountryInfo"
        ))
        .header("Authorization", format!("Bearer {token}"))
        .header("x-client-id", APP_ID)
        .header("x-huid", uid)
        .header("x-ts", now_ms().to_string())
        .header("x-version", HEALTH_VERSION)
        .send()
        .await
        .map_err(|e| format!("Huawei homeCountryInfo request failed: {e}"))?;
    let json = read_small_json(response).await?;
    routing_from_home_country(&json)
}

async fn read_small_json(mut response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    if !status.is_success() {
        return Err(format!("Huawei auth HTTP {status}"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("read response: {e}"))?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_SESSION_BODY_BYTES {
            return Err("Huawei auth response exceeded 64 KiB".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("Huawei auth JSON parse failed: {e}"))
}

#[cfg(test)]
#[path = "huawei_auth_tests.rs"]
mod tests;
