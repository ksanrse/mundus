//! «Сообщить об ошибке» и «Предложить идею»: Engine собирает логи за выбранное
//! окно, хвосты крешей и мету сборки, шлёт отчёт на ingest-приёмник и отдаёт
//! приложению номер заведённого тикета.
//!
//! Приложение не знает ни ОС, ни путей: логи, креши и мета — работа Engine
//! (`AGENTS.md`, «Границы»). UI присылает только `{kind, title, description,
//! window}`.
//!
//! Анонимность жёсткая: ни IP, ни пользователя, ни домашних путей в payload.
//! Логи уже прошли `RedactingWriter`, здесь они чистятся ещё раз, а `meta` —
//! только version/channel/os/arch и анонимный `deviceKey` этого экземпляра.
//!
//! Кроме ручных отчётов Engine отправляет авто-отчёт о краше при старте
//! (`auto_crash`): тот же payload и тот же POST, но без участия человека.

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};

pub mod auto_crash;
mod logs;
use logs::*;

/// Ingest-приёмник отчётов: Worker, который заводит тикет в Linear.
const INGEST_URL: &str = "https://mundus-reports.kazajackyyy.workers.dev/ingest";
/// Общий токен приёма: он выдаётся приложениям именно для встраивания в код.
const INGEST_TOKEN: &str = "09372943d42ff8c6e450aea9f6ec13ddb5e607ada647da5a";

const MAX_TITLE_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 4_000;

/// Анонимный ключ экземпляра: `<data_dir>/device-key.txt`. Приёмник считает по
/// нему rate limit и склеивает повторы одного устройства, но связать ключ с
/// человеком нечем — он родился здесь и никуда больше не пишется.
const DEVICE_KEY_FILE: &str = "device-key.txt";

/// Окно логов, которое пользователь выбирает в диалоге.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Window {
    Hour1,
    Hour3,
    Hour24,
}

impl Window {
    fn parse(value: Option<&Value>) -> Result<Self, String> {
        match value.and_then(Value::as_str).unwrap_or("3h") {
            "1h" => Ok(Self::Hour1),
            "3h" => Ok(Self::Hour3),
            "24h" => Ok(Self::Hour24),
            _ => Err("Окно логов: ожидается 1h, 3h или 24h".to_owned()),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Hour1 => "1h",
            Self::Hour3 => "3h",
            Self::Hour24 => "24h",
        }
    }

    fn span(self) -> Duration {
        match self {
            Self::Hour1 => Duration::hours(1),
            Self::Hour3 => Duration::hours(3),
            Self::Hour24 => Duration::hours(24),
        }
    }
}

/// Разобранный запрос приложения — всё, что разрешено получить от UI.
struct Report {
    kind: &'static str,
    title: String,
    description: String,
    window: Window,
}

impl Report {
    fn parse(params: &Value) -> Result<Self, String> {
        let kind = match params.get("kind").and_then(Value::as_str) {
            Some("bug") => "bug",
            Some("feature") => "feature",
            // Авто-отчёт о краше приходит не из UI, а из `auto_crash`; разбор
            // общий, чтобы payload у обоих путей был один.
            Some("crash") => "crash",
            _ => return Err("Вид отчёта: ожидается bug, feature или crash".to_owned()),
        };
        let title = required_text(params.get("title"), MAX_TITLE_CHARS, "Заголовок")?;
        let description = text(params.get("description"), MAX_DESCRIPTION_CHARS);
        Ok(Self {
            kind,
            title,
            description,
            window: window(kind, params.get("window"))?,
        })
    }
}

/// Окно логов: у падения оно всегда одно — час до краша. Выбор человека
/// (`window`) на авто-отчёт не влияет.
fn window(kind: &str, value: Option<&Value>) -> Result<Window, String> {
    if kind == "crash" {
        return Ok(Window::Hour1);
    }
    Window::parse(value)
}

fn required_text(value: Option<&Value>, max_chars: usize, field: &str) -> Result<String, String> {
    let text = value.and_then(Value::as_str).unwrap_or_default().trim();
    if text.is_empty() {
        return Err(format!("{field}: пустое поле"));
    }
    if text.chars().count() > max_chars {
        return Err(format!("{field}: не длиннее {max_chars} символов"));
    }
    Ok(text.to_owned())
}

fn text(value: Option<&Value>, max_chars: usize) -> String {
    value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

/// Собирает и отправляет отчёт. Ответ приёмника (`identifier`/`url` тикета)
/// возвращается как есть, ошибка — текстом, который приложение покажет.
pub(crate) async fn submit(data_dir: &Path, params: &Value) -> Result<Value, String> {
    let request = Report::parse(params)?;
    let body = payload(data_dir, &request, Utc::now());
    let answer = deliver(&body).await;
    let identifier = answer
        .as_ref()
        .ok()
        .and_then(|data| data.pointer("/issue/identifier"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("-")
        .to_owned();
    // В лог — только вид отчёта и итог: заголовок и описание это данные
    // пользователя, им в логах не место.
    match &answer {
        Ok(_) => tracing::info!(
            kind = request.kind,
            window = request.window.as_str(),
            identifier = %identifier,
            bytes = body.to_string().len(),
            "report submitted"
        ),
        Err(error) => tracing::warn!(
            kind = request.kind,
            window = request.window.as_str(),
            error = %error,
            "report not submitted"
        ),
    }
    answer
}

/// Один POST на приёмник: общий путь ручного отчёта и авто-отчёта о краше.
async fn deliver(body: &Value) -> Result<Value, String> {
    let client = engine_base::http::client_builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|error| format!("HTTP-клиент не собрался: {error}"))?;
    post(&client, INGEST_URL, body).await
}

/// Тело запроса к ingest-приёмнику.
fn payload(data_dir: &Path, request: &Report, now: DateTime<Utc>) -> Value {
    payload_with_logs(data_dir, request, now, None)
}

/// То же тело, но `logs` можно подменить: авто-отчёт о краше кладёт хвост
/// именно своего panic-файла, а не трёх самых свежих.
fn payload_with_logs(
    data_dir: &Path,
    request: &Report,
    now: DateTime<Utc>,
    logs: Option<String>,
) -> Value {
    let logs = logs.unwrap_or_else(|| logs_text(data_dir, now - request.window.span(), now));
    json!({
        "app": "mundus",
        "kind": request.kind,
        "title": request.title,
        "description": request.description,
        "logs": logs,
        "meta": meta(data_dir),
    })
}

/// Мета сборки: только то, что помогает разобрать отчёт, и ничего о человеке.
fn meta(data_dir: &Path) -> Value {
    json!({
        "version": crate::build_info::display_version(),
        "channel": crate::build_info::channel(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "deviceKey": device_key(data_dir),
    })
}

/// Анонимный ключ экземпляра: случайный UUID, записанный при первом отчёте и
/// переиспользуемый дальше. Испорченный или нечитаемый файл заменяется новым
/// ключом, а не ошибкой — отчёт важнее идентичности.
fn device_key(data_dir: &Path) -> String {
    let path = data_dir.join(DEVICE_KEY_FILE);
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let existing = existing.trim();
        if !existing.is_empty() {
            return existing.to_owned();
        }
    }
    let key = uuid::Uuid::new_v4().to_string();
    if let Err(error) = std::fs::write(&path, &key) {
        tracing::warn!(error = %error, "device key not persisted");
    }
    key
}

/// Сколько раз пытаемся отправить отчёт: первая попытка + один повтор на
/// серверную ошибку приёмника. Клиентские отказы (4xx) не повторяются.
const MAX_ATTEMPTS: usize = 2;
/// Пауза между попытками: приёмник на холодном старте отвечает 502.
const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(1500);

/// POST на приёмник. Успех — номер и адрес тикета, любой другой ответ —
/// текст, который человек увидит в диалоге. Серверная ошибка (5xx) или
/// `create_failed` — один повтор после паузы (MNDS-36: 11 декабря тикет не
/// создался из-за холодного 502, хотя сам сервис был жив).
async fn post(client: &reqwest::Client, url: &str, body: &Value) -> Result<Value, String> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        let response = client
            .post(url)
            .header("authorization", format!("Bearer {INGEST_TOKEN}"))
            .json(body)
            .send()
            .await
            .map_err(|error| format!("Сервис отчётов недоступен: {error}"))?;
        let status = response.status();
        let answer: Value = response.json().await.unwrap_or(Value::Null);
        if status.is_success() && answer.get("ok").and_then(Value::as_bool) == Some(true) {
            let issue = json!({
                "identifier": answer
                    .pointer("/issue/identifier")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                "url": answer.pointer("/issue/url").and_then(Value::as_str).unwrap_or_default(),
            });
            if issue["identifier"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
            {
                return Ok(json!({ "issue": issue }));
            }
            return Err("Сервис отчётов ответил без тикета".to_owned());
        }
        // Диалог показывает человеку `error`/`detail`, полный ответ идёт в лог.
        tracing::warn!(
            status = status.as_u16(),
            attempt,
            answer = %ingest_log_line(status, &answer),
            "ingest refused the report"
        );
        let retryable = status.is_server_error()
            || answer.get("error").and_then(Value::as_str) == Some("create_failed");
        if retryable && attempt < MAX_ATTEMPTS {
            tokio::time::sleep(RETRY_DELAY).await;
            continue;
        }
        return Err(ingest_error(
            status,
            answer
                .get("detail")
                .and_then(Value::as_str)
                .or_else(|| answer.get("error").and_then(Value::as_str)),
        ));
    }
}

/// Строка в лог для отказа приёмника: HTTP-код и его собственный ответ целиком.
/// Настоящая причина (11 дек 2026 — `linear: 403`) приходит в `detail`; она же
/// теперь уходит и в текст ошибки для диалога — без этой строки её добывает
/// только curl.
fn ingest_log_line(status: reqwest::StatusCode, answer: &Value) -> String {
    let field = |key: &str| {
        answer
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let text = match (field("error"), field("detail")) {
        (Some(error), Some(detail)) => format!("{error}: {detail}"),
        (Some(error), None) => error.to_owned(),
        (None, Some(detail)) => detail.to_owned(),
        // Не конверт приёмника (пустое тело, HTML прокси): тело как есть.
        (None, None) => answer.to_string(),
    };
    format!("{} {text}", status.as_u16())
}

/// Коды приёмника по-русски: 401/400/413/429/502 приходят с `{ok:false,error}`,
/// и эта строка идёт прямо в диалог.
fn ingest_error(status: reqwest::StatusCode, detail: Option<&str>) -> String {
    let reason = match status.as_u16() {
        400 => "Сервис отчётов не принял запрос",
        401 => "Приложение не прошло проверку токена",
        413 => "Отчёт слишком большой",
        429 => "Слишком много отчётов — попробуйте позже",
        502 => "Сервис отчётов недоступен",
        _ => "Отчёт не отправился",
    };
    match detail.map(str::trim).filter(|detail| !detail.is_empty()) {
        Some(detail) => format!("{reason} (HTTP {}, {detail})", status.as_u16()),
        None => format!("{reason} (HTTP {})", status.as_u16()),
    }
}

#[cfg(test)]
#[path = "report/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "report/retry_tests.rs"]
mod retry_tests;
