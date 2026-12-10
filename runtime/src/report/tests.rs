use super::*;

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
/// прошли `RedactingWriter`, а мета состоит ровно из четырёх полей.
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
    assert_eq!(body["meta"].as_object().unwrap().len(), 4);
    let logs = body["logs"].as_str().unwrap();
    assert!(logs.contains("failed"), "логи попали в отчёт: {logs}");
    assert!(!logs.contains("alice"), "путь остался в логах: {logs}");
}

#[test]
fn parse_requires_kind_and_title_and_a_known_window() {
    assert!(Report::parse(&json!({ "kind": "bug", "title": "x", "window": "1h" })).is_ok());
    assert!(Report::parse(&json!({ "kind": "feature", "title": "x" })).is_ok());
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
                "issue": { "identifier": "MNDS-10", "url": "https://linear.app/mundus/issue/MNDS-10" },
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
