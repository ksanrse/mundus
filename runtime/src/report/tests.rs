use super::*;

use std::sync::{Arc, Mutex};

use httpmock::MockServer;

fn record(at: DateTime<Utc>, message: &str) -> String {
    json!({
        "timestamp": at.to_rfc3339(),
        "level": "INFO",
        "fields": { "message": message },
    })
    .to_string()
}

fn report(window: Window) -> Report {
    Report {
        kind: "bug",
        title: "Не сохраняется заметка".to_owned(),
        description: "Шаги: открыть, нажать, ждать".to_owned(),
        window,
    }
}

/// Окно фильтрует записи по отметке времени внутри JSON, а не по строкам
/// файла: сутки логов начинаются там, где начинается окно.
#[test]
fn window_keeps_only_records_inside_it() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let now = Utc::now();
    let body = [
        record(now - Duration::minutes(10), "recent"),
        record(now - Duration::hours(2), "two hours ago"),
        record(now - Duration::hours(10), "ten hours ago"),
        "not a json line".to_owned(),
    ]
    .join("\n");
    std::fs::write(
        logs.join(format!("mundus-engine.{}", now.date_naive())),
        body,
    )
    .unwrap();

    let three = window_lines(&logs, now - Window::Hour3.span(), now);
    assert!(three.contains("recent"));
    assert!(three.contains("two hours ago"));
    assert!(!three.contains("ten hours ago"));
    assert!(!three.contains("not a json line"));

    let day = window_lines(&logs, now - Window::Hour24.span(), now);
    assert!(day.contains("ten hours ago"));
}

/// Окно, начавшееся до полуночи, читает и вчерашний файл: сутки логов
/// лежат в двух файлах, а не в одном.
#[test]
fn window_reads_yesterday_before_today() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let now = Utc::now();
    let yesterday = now.date_naive() - chrono::Days::new(1);
    std::fs::write(
        logs.join(format!("mundus-engine.{yesterday}")),
        record(now - Duration::hours(23), "yesterday record"),
    )
    .unwrap();
    std::fs::write(
        logs.join(format!("mundus-engine.{}", now.date_naive())),
        record(now - Duration::minutes(5), "today record"),
    )
    .unwrap();

    let lines = window_lines(&logs, now - Window::Hour24.span(), now);
    let yesterday_at = lines.find("yesterday record").expect("yesterday is read");
    let today_at = lines.find("today record").expect("today is read");
    assert!(yesterday_at < today_at, "старое идёт перед новым");
}

/// Креши: три самых свежих файла, от каждого — последние строки.
#[test]
fn crash_tails_take_the_newest_files_and_their_last_lines() {
    let dir = tempfile::tempdir().unwrap();
    let crashes = dir.path().join("crashes");
    std::fs::create_dir_all(&crashes).unwrap();
    for day in 1..=5 {
        let body = (0..250)
            .map(|line| format!("line-{day}-{line}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(
            crashes.join(format!("panic-2026-11-0{day}T00-00-00.000Z.log")),
            body,
        )
        .unwrap();
    }

    let tails = crash_tails(&crashes);
    assert!(tails.contains("line-5-249"));
    assert!(tails.contains("line-3-249"));
    assert!(!tails.contains("line-2-249"));
    assert!(tails.contains("line-5-50"));
    assert!(!tails.contains("line-5-0\n"));
}

/// Payload несёт мету сборки и логи, но ни одного домашнего пути: логи уже
/// прошли `RedactingWriter`, а мета состоит ровно из пяти полей.
#[test]
fn payload_carries_meta_and_no_personal_paths() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let now = Utc::now();
    std::fs::write(
        logs.join(format!("mundus-engine.{}", now.date_naive())),
        record(
            now - Duration::minutes(1),
            r"open C:\Users\alice\vault\note.md failed",
        ),
    )
    .unwrap();

    let body = payload(dir.path(), &report(Window::Hour3), now);

    assert_eq!(body["app"], "mundus");
    assert_eq!(body["kind"], "bug");
    assert_eq!(body["title"], "Не сохраняется заметка");
    assert_eq!(
        body["meta"]["version"],
        crate::build_info::display_version()
    );
    assert_eq!(body["meta"]["channel"], crate::build_info::channel());
    assert_eq!(body["meta"]["os"], std::env::consts::OS);
    assert_eq!(body["meta"]["arch"], std::env::consts::ARCH);
    assert_eq!(body["meta"].as_object().unwrap().len(), 5);
    // Ключ экземпляра — случайный UUID, а не имя машины и не пользователь.
    let key = body["meta"]["deviceKey"].as_str().unwrap();
    assert_eq!(key.len(), 36, "deviceKey не UUID: {key}");
    let logs = body["logs"].as_str().unwrap();
    assert!(logs.contains("failed"), "логи попали в отчёт: {logs}");
    assert!(!logs.contains("alice"), "путь остался в логах: {logs}");
}

/// Ключ живёт в data_dir и переиспользуется: один экземпляр — один ключ.
#[test]
fn device_key_is_created_once_and_reused() {
    let dir = tempfile::tempdir().unwrap();
    let first = device_key(dir.path());
    assert!(dir.path().join(DEVICE_KEY_FILE).exists());
    assert_eq!(device_key(dir.path()), first);

    // Испорченный файл не отменяет отчёт: ключ просто рождается заново.
    std::fs::write(dir.path().join(DEVICE_KEY_FILE), "  \n").unwrap();
    let fresh = device_key(dir.path());
    assert!(!fresh.is_empty());
    assert_eq!(device_key(dir.path()), fresh);
}

#[test]
fn parse_requires_kind_and_title_and_a_known_window() {
    assert!(Report::parse(&json!({ "kind": "bug", "title": "x", "window": "1h" })).is_ok());
    assert!(Report::parse(&json!({ "kind": "feature", "title": "x" })).is_ok());
    assert!(Report::parse(&json!({ "kind": "crash", "title": "x" })).is_ok());
    assert!(Report::parse(&json!({ "kind": "other", "title": "x" })).is_err());
    assert!(Report::parse(&json!({ "kind": "bug", "title": "   " })).is_err());
    assert!(Report::parse(&json!({ "kind": "bug", "title": "x", "window": "2h" })).is_err());
    assert!(
        Report::parse(&json!({ "kind": "bug", "title": "я".repeat(MAX_TITLE_CHARS + 1) })).is_err()
    );
    // Окно по умолчанию — три часа.
    assert_eq!(
        Report::parse(&json!({ "kind": "feature", "title": "x" }))
            .unwrap()
            .window,
        Window::Hour3
    );
    // У падения окно всегда час, что бы ни прислали.
    assert_eq!(
        Report::parse(&json!({ "kind": "crash", "title": "x", "window": "24h" }))
            .unwrap()
            .window,
        Window::Hour1
    );
}

/// Отчёт не должен упереться в приёмник: хвост длинных логов берётся с конца,
/// а не с начала — интересно то, что случилось только что.
#[test]
fn keep_tail_cuts_the_oldest_part_and_respects_chars() {
    let text = "старое\nсвежее";
    assert_eq!(keep_tail(text, 1024), text);
    let cut = keep_tail(text, 8);
    assert!(cut.starts_with("[обрезано]"));
    // Отрезано начало, свежий хвост сохранён целиком.
    assert!(text.ends_with(cut.trim_start_matches("[обрезано]\n")));
}

#[tokio::test]
async fn post_returns_the_ticket_the_receiver_created() {
    let server = MockServer::start_async().await;
    let mock = server
        .mock_async(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/ingest")
                .header("authorization", format!("Bearer {INGEST_TOKEN}"));
            then.status(200).json_body(json!({
                "ok": true,
                "deduplicated": false,
                "issue": {
                    "identifier": "MNDS-10",
                    "url": "https://linear.app/mundus/issue/MNDS-10",
                },
            }));
        })
        .await;

    let answer = post(
        &engine_base::http::client(),
        &format!("{}/ingest", server.base_url()),
        &json!({ "app": "mundus" }),
    )
    .await
    .unwrap();

    assert_eq!(answer["issue"]["identifier"], "MNDS-10");
    assert_eq!(
        answer["issue"]["url"],
        "https://linear.app/mundus/issue/MNDS-10"
    );
    mock.assert_async().await;
}

/// Отказ приёмника показывается человеку его собственным текстом.
#[tokio::test]
async fn post_surfaces_the_receiver_error_text() {
    let server = MockServer::start_async().await;
    server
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

    assert!(error.contains("Слишком много отчётов"), "текст: {error}");
    assert!(error.contains("rate limited"), "текст: {error}");
    assert!(error.contains("429"), "текст: {error}");
}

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

    mock.assert_hits_async(2).await;
    assert!(error.contains("linear: 403"), "detail не дошёл до текста: {error}");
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

    mock.assert_hits_async(1).await;
    assert!(error.contains("rate limited"), "текст: {error}");
}

/// Причина отказа доходит до лога целиком: `detail` не попадает ни в диалог,
/// ни в текст ошибки, и без этой строки 502 с `linear: 403` виден только curl.
#[test]
fn ingest_log_line_carries_the_detail_the_dialog_drops() {
    use reqwest::StatusCode;
    let answer = json!({
        "ok": false,
        "error": "create_failed",
        "detail": "Error: linear: 403",
    });

    let line = ingest_log_line(StatusCode::BAD_GATEWAY, &answer);
    assert!(line.contains("502"), "строка: {line}");
    assert!(line.contains("create_failed"), "строка: {line}");
    assert!(line.contains("linear: 403"), "строка: {line}");
}

/// Тело без `detail`: код и `error` на месте, лишнего хвоста нет.
#[test]
fn ingest_log_line_without_detail_keeps_status_and_error() {
    use reqwest::StatusCode;
    let answer = json!({ "ok": false, "error": "rate limited" });
    assert_eq!(
        ingest_log_line(StatusCode::TOO_MANY_REQUESTS, &answer),
        "429 rate limited"
    );
}

/// Не конверт приёмника (HTML прокси, пустое тело) — в лог идёт тело как есть,
/// иначе причина 5xx потеряется совсем.
#[test]
fn ingest_log_line_falls_back_to_the_raw_body() {
    use reqwest::StatusCode;
    let body = json!("<html>bad gateway</html>");
    assert!(
        ingest_log_line(StatusCode::BAD_GATEWAY, &body).contains("bad gateway"),
        "тело потерялось"
    );
    assert!(
        ingest_log_line(StatusCode::BAD_GATEWAY, &Value::Null).contains("502"),
        "код потерялся"
    );
}

#[test]
fn every_receiver_status_has_its_own_sentence() {
    use reqwest::StatusCode;
    for status in [400, 401, 413, 429, 502] {
        let text = ingest_error(StatusCode::from_u16(status).unwrap(), None);
        assert!(text.contains(&status.to_string()), "текст: {text}");
        assert_ne!(
            text,
            ingest_error(StatusCode::NOT_FOUND, None),
            "код {status} не должен читаться как «неизвестный»"
        );
    }
}

/// Падение, оставленное прошлым запуском: файл в `<data_dir>/crashes`.
fn panic_file(dir: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

fn mark_handled(path: &std::path::Path) {
    std::fs::write(format!("{}.handled", path.display()), "sent\n").unwrap();
}

fn handled_exists(path: &std::path::Path) -> bool {
    std::path::Path::new(&format!("{}.handled", path.display())).exists()
}

/// Новый — тот panic-файл, рядом с которым нет `.handled`: отправленный отчёт
/// второй раз не уходит, а старые файлы не мешают свежему.
#[test]
fn pending_crashes_are_the_unmarked_ones() {
    let dir = tempfile::tempdir().unwrap();
    let crashes = dir.path().join("crashes");
    let sent = panic_file(
        &crashes,
        "panic-2026-11-01T00-00-00.000Z.log",
        "mundus-engine v1 crashed\n",
    );
    mark_handled(&sent);
    let fresh = panic_file(
        &crashes,
        "panic-2026-11-02T00-00-00.000Z.log",
        "mundus-engine v1 crashed\n",
    );
    // Не panic-файл рядом не должен сойти за падение.
    panic_file(&crashes, "notes.txt", "не падение");

    let pending = auto_crash::pending(dir.path());
    assert_eq!(pending, vec![fresh]);
}

/// Отчёт уходит один раз: после успешной отправки рядом лежит флаг, и
/// следующий старт Engine молчит.
#[tokio::test]
async fn a_successful_send_marks_the_crash_handled() {
    let dir = tempfile::tempdir().unwrap();
    let crashes = dir.path().join("crashes");
    let crash = panic_file(
        &crashes,
        "panic-2026-11-01T00-00-00.000Z.log",
        "mundus-engine v0.9.0 crashed\nlocation: src/main.rs:1:1\n",
    );
    let sent = Arc::new(Mutex::new(Vec::new()));

    let recorder = Arc::clone(&sent);
    auto_crash::sweep(dir.path(), |body| {
        let recorder = Arc::clone(&recorder);
        async move {
            recorder.lock().unwrap().push(body.clone());
            Ok::<_, String>(body)
        }
    })
    .await;

    assert!(handled_exists(&crash), "флаг не поставлен");

    {
        let bodies = sent.lock().unwrap();
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["kind"], "crash");
        assert_eq!(bodies[0]["app"], "mundus");
        assert_eq!(bodies[0]["title"], "mundus-engine v0.9.0 crashed");
        let logs = bodies[0]["logs"].as_str().unwrap();
        assert!(
            logs.contains("--- panic-"),
            "хвост паники потерялся: {logs}"
        );
        assert!(
            logs.contains("src/main.rs"),
            "хвост паники потерялся: {logs}"
        );
    }

    // Второй старт: файл помечен, отправлять нечего.
    let twice = Arc::clone(&sent);
    auto_crash::sweep(dir.path(), |body| {
        let twice = Arc::clone(&twice);
        async move {
            twice.lock().unwrap().push(body.clone());
            Ok::<_, String>(body)
        }
    })
    .await;
    assert_eq!(sent.lock().unwrap().len(), 1, "отчёт ушёл повторно");
}

/// Неудачная отправка флага не ставит: файл подождёт следующего старта.
#[tokio::test]
async fn a_failed_send_leaves_the_crash_unmarked() {
    let dir = tempfile::tempdir().unwrap();
    let crash = panic_file(
        &dir.path().join("crashes"),
        "panic-2026-11-01T00-00-00.000Z.log",
        "mundus-engine v1 crashed\n",
    );

    auto_crash::sweep(dir.path(), |_body| async move {
        Err::<Value, String>("Сервис отчётов недоступен".to_owned())
    })
    .await;

    assert!(!handled_exists(&crash), "флаг поставлен без отправки");
    assert_eq!(auto_crash::pending(dir.path()), vec![crash]);
}

/// Заголовок тикета — первая строка panic-файла, не длиннее того, что примет
/// приёмник; логи несутся тем же payload'ом, что у ручного отчёта.
#[test]
fn crash_title_is_the_first_line_of_the_panic() {
    let dir = tempfile::tempdir().unwrap();
    let now = Utc::now();
    let crash = panic_file(
        &dir.path().join("crashes"),
        "panic-2026-11-01T00-00-00.000Z.log",
        "mundus-engine v0.9.0 crashed\nmessage: [REDACTED_PANIC_PAYLOAD]\n",
    );

    let body = auto_crash::body_for(dir.path(), &crash, now);
    assert_eq!(body["kind"], "crash");
    assert_eq!(body["title"], "mundus-engine v0.9.0 crashed");
    assert!(body.get("app").is_some(), "payload собран общим путём");
    assert!(body["logs"]
        .as_str()
        .unwrap()
        .contains("[REDACTED_PANIC_PAYLOAD]"));

    let long = panic_file(
        &dir.path().join("crashes"),
        "panic-2026-11-02T00-00-00.000Z.log",
        &format!("{}\n", "я".repeat(MAX_TITLE_CHARS + 50)),
    );
    let title = auto_crash::title(&std::fs::read_to_string(&long).unwrap());
    assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
}
