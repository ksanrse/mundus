#![allow(clippy::unwrap_used)]

// App labels resolved from legacy `tracked_apps.display_name` values, which
// used to hold the window title captured with the session. The read paths show
// one app label per row; the stored records stay untouched.

use super::*;

fn titled_app(id: &str, display_name: Option<&str>, process_name: &str, path: &str) -> TrackedApp {
    let mut app = make_tracked_app(id);
    app.exe_path = path.replace("c:\\", "C:\\");
    app.normalized_exe_path = path.to_string();
    app.process_name = process_name.to_string();
    app.display_name = display_name.map(str::to_string);
    app
}

fn titled_session(app: &TrackedApp, id: &str, title: &str) -> UsageSession {
    let mut session = make_usage_session(id, &app.id);
    session.exe_path = app.exe_path.clone();
    session.process_name = app.process_name.clone();
    session.window_title = Some(title.to_string());
    session
}

#[test]
fn legacy_window_titles_resolve_to_one_app_label() {
    // Two window titles of one exe used to read as two different apps, each
    // labelled with the open document.
    let conn = setup_db();
    let code = titled_app(
        "app-code",
        Some("main.rs - Mundus - Visual Studio Code"),
        "Code.exe",
        "c:\\apps\\code\\code.exe",
    );
    crate::usage::upsert_tracked_app(&conn, &code).unwrap();

    let mut first = titled_session(&code, "s-first", "main.rs - Mundus - Visual Studio Code");
    first.foreground_ms = 600_000;
    stamp_session_days_ago(&mut first, 4);
    let mut second = titled_session(&code, "s-second", "lib.rs - Mundus - Visual Studio Code");
    second.foreground_ms = 300_000;
    stamp_session_days_ago(&mut second, 2);
    crate::usage::upsert_usage_session(&conn, &first).unwrap();
    crate::usage::upsert_usage_session(&conn, &second).unwrap();

    let snapshot = crate::usage_queries::load_usage_analytics(&conn, 21, 10, 24, None).unwrap();
    assert_eq!(snapshot.top_apps.len(), 1);
    assert_eq!(snapshot.top_apps[0].display_name, "Visual Studio Code");
    assert_eq!(snapshot.top_apps[0].process_name, "Code.exe");
    assert_eq!(snapshot.top_apps[0].foreground_ms, 900_000);
    assert_eq!(snapshot.top_apps[0].sessions, 2);

    let labels = snapshot
        .recent_sessions
        .iter()
        .map(|row| row.display_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(labels, vec!["Visual Studio Code", "Visual Studio Code"]);
    // The title is not thrown away: it keeps its own field.
    let titles = snapshot
        .recent_sessions
        .iter()
        .filter_map(|row| row.window_title.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(
        titles,
        vec![
            "lib.rs - Mundus - Visual Studio Code",
            "main.rs - Mundus - Visual Studio Code"
        ]
    );

    let candidates = crate::usage_queries::list_recent_usage_processes(&conn, 10).unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].display_name, "Visual Studio Code");
    assert_eq!(candidates[0].process_name.as_deref(), Some("Code.exe"));
}

#[test]
fn profile_and_workspace_names_are_not_application_labels() {
    for (title, process, expected) in [
        (
            "Gmail - Google Chrome - Profile 1",
            "chrome.exe",
            "Google Chrome",
        ),
        ("Discord — Chat", "Discord.exe", "Discord"),
        ("Notes | Personal workspace", "Editor.exe", "Editor"),
        ("Untitled", "Editor.exe", "Editor"),
        (
            "Visual Studio Code - Insiders",
            "Code - Insiders.exe",
            "Visual Studio Code - Insiders",
        ),
    ] {
        let conn = setup_db();
        let app = titled_app("app", Some(title), process, "c:\\apps\\demo.exe");
        crate::usage::upsert_tracked_app(&conn, &app).unwrap();
        let mut session = titled_session(&app, "session", title);
        stamp_session_days_ago(&mut session, 0);
        crate::usage::upsert_usage_session(&conn, &session).unwrap();
        let stats = crate::usage_queries::load_usage_analytics(&conn, 1, 1, 1, None).unwrap();
        assert_eq!(stats.top_apps[0].display_name, expected, "{title}");
        assert_eq!(stats.recent_sessions[0].display_name, expected);
        assert_eq!(
            stats.recent_sessions[0].window_title.as_deref(),
            Some(title)
        );
        let picker = crate::usage_queries::list_recent_usage_processes(&conn, 1).unwrap();
        assert_eq!(picker[0].display_name, expected);
    }
}

#[test]
fn legitimate_product_name_is_shown_as_stored() {
    // The product's own name is not a document, and a session whose title
    // repeats it is not evidence of a legacy name.
    let conn = setup_db();
    let code = titled_app(
        "app-code",
        Some("Visual Studio Code"),
        "Code.exe",
        "c:\\apps\\code\\code.exe",
    );
    crate::usage::upsert_tracked_app(&conn, &code).unwrap();

    let mut opened = titled_session(&code, "s-open", "main.rs - Mundus - Visual Studio Code");
    stamp_session_days_ago(&mut opened, 4);
    let mut idle = titled_session(&code, "s-idle", "Visual Studio Code");
    stamp_session_days_ago(&mut idle, 2);
    crate::usage::upsert_usage_session(&conn, &opened).unwrap();
    crate::usage::upsert_usage_session(&conn, &idle).unwrap();

    let snapshot = crate::usage_queries::load_usage_analytics(&conn, 21, 10, 24, None).unwrap();
    assert_eq!(snapshot.top_apps[0].display_name, "Visual Studio Code");
    for row in &snapshot.recent_sessions {
        assert_eq!(row.display_name, "Visual Studio Code");
    }
    let candidates = crate::usage_queries::list_recent_usage_processes(&conn, 10).unwrap();
    assert_eq!(candidates[0].display_name, "Visual Studio Code");
    let found = crate::usage_queries::search_usage_processes(&conn, "visual studio", 10).unwrap();
    assert_eq!(found[0].display_name, "Visual Studio Code");
}

#[test]
fn product_name_with_a_hyphen_is_not_split() {
    // "Visual Studio Code - Insiders" is one product name: no naive split on
    // hyphens.
    let conn = setup_db();
    let insiders = titled_app(
        "app-insiders",
        Some("Visual Studio Code - Insiders"),
        "Code - Insiders.exe",
        "c:\\apps\\code-insiders\\code - insiders.exe",
    );
    crate::usage::upsert_tracked_app(&conn, &insiders).unwrap();
    let mut session = titled_session(
        &insiders,
        "s-insiders",
        "main.rs - Visual Studio Code - Insiders",
    );
    stamp_session_days_ago(&mut session, 2);
    crate::usage::upsert_usage_session(&conn, &session).unwrap();

    let snapshot = crate::usage_queries::load_usage_analytics(&conn, 21, 10, 24, None).unwrap();
    assert_eq!(
        snapshot.top_apps[0].display_name,
        "Visual Studio Code - Insiders"
    );
    assert_eq!(
        snapshot.recent_sessions[0].display_name,
        "Visual Studio Code - Insiders"
    );
}

#[test]
fn legacy_document_name_falls_back_to_the_exe_name() {
    // A bare document title carries no app label; the stable exe name is the
    // fallback, never the document.
    let conn = setup_db();
    let notepad = titled_app(
        "app-notepad",
        Some("README.md"),
        "Notepad.exe",
        "c:\\apps\\notepad\\notepad.exe",
    );
    crate::usage::upsert_tracked_app(&conn, &notepad).unwrap();
    let mut session = titled_session(&notepad, "s-readme", "README.md - Notepad");
    stamp_session_days_ago(&mut session, 2);
    crate::usage::upsert_usage_session(&conn, &session).unwrap();

    let snapshot = crate::usage_queries::load_usage_analytics(&conn, 21, 10, 24, None).unwrap();
    assert_eq!(snapshot.top_apps[0].display_name, "Notepad");
    assert_eq!(snapshot.recent_sessions[0].display_name, "Notepad");
    assert_eq!(
        snapshot.recent_sessions[0].window_title.as_deref(),
        Some("README.md - Notepad")
    );
    let candidates = crate::usage_queries::list_recent_usage_processes(&conn, 10).unwrap();
    assert_eq!(candidates[0].display_name, "Notepad");
}

#[test]
fn app_without_stored_name_keeps_the_process_fallback() {
    let conn = setup_db();
    let bare = titled_app(
        "app-bare",
        None,
        "Notepad.exe",
        "c:\\apps\\notepad\\notepad.exe",
    );
    crate::usage::upsert_tracked_app(&conn, &bare).unwrap();
    let mut session = titled_session(&bare, "s-bare", "README.md - Notepad");
    stamp_session_days_ago(&mut session, 2);
    crate::usage::upsert_usage_session(&conn, &session).unwrap();

    let snapshot = crate::usage_queries::load_usage_analytics(&conn, 21, 10, 24, None).unwrap();
    assert_eq!(snapshot.top_apps[0].display_name, "Notepad.exe");
    assert_eq!(snapshot.recent_sessions[0].display_name, "Notepad.exe");
    let candidates = crate::usage_queries::list_recent_usage_processes(&conn, 10).unwrap();
    assert_eq!(candidates[0].display_name, "Notepad.exe");
}

#[test]
fn resolved_labels_keep_active_time_ranking() {
    // Idle time is not activity: a legacy-titled app with a huge idle tail
    // ranks below an app with less visible time but more focus.
    let conn = setup_db();
    let code = titled_app(
        "app-code",
        Some("main.rs - Mundus - Visual Studio Code"),
        "Code.exe",
        "c:\\apps\\code\\code.exe",
    );
    let notes = titled_app(
        "app-notes",
        Some("Notes"),
        "Notes.exe",
        "c:\\apps\\notes\\notes.exe",
    );
    crate::usage::upsert_tracked_app(&conn, &code).unwrap();
    crate::usage::upsert_tracked_app(&conn, &notes).unwrap();

    let mut idle_heavy = titled_session(&code, "s-idle", "main.rs - Mundus - Visual Studio Code");
    idle_heavy.runtime_ms = 900_000;
    idle_heavy.foreground_ms = 120_000;
    idle_heavy.idle_ms = 780_000;
    stamp_session_days_ago(&mut idle_heavy, 4);
    let mut focused = titled_session(&notes, "s-focus", "Notes");
    focused.runtime_ms = 400_000;
    focused.foreground_ms = 400_000;
    focused.idle_ms = 0;
    stamp_session_days_ago(&mut focused, 2);
    crate::usage::upsert_usage_session(&conn, &idle_heavy).unwrap();
    crate::usage::upsert_usage_session(&conn, &focused).unwrap();

    let snapshot = crate::usage_queries::load_usage_analytics(&conn, 21, 10, 24, None).unwrap();
    assert_eq!(snapshot.top_apps[0].display_name, "Notes");
    assert_eq!(snapshot.top_apps[0].foreground_ms, 400_000);
    assert_eq!(snapshot.top_apps[1].display_name, "Visual Studio Code");
    assert_eq!(snapshot.top_apps[1].foreground_ms, 120_000);
    assert_eq!(snapshot.top_apps[1].idle_ms, 780_000);
    assert_eq!(snapshot.summary.total_foreground_ms, 520_000);
}

#[test]
fn process_search_matches_a_legacy_title_and_shows_the_app_label() {
    let conn = setup_db();
    let notepad = titled_app(
        "app-notepad",
        Some("README.md - Notepad"),
        "Notepad.exe",
        "c:\\apps\\notepad\\notepad.exe",
    );
    crate::usage::upsert_tracked_app(&conn, &notepad).unwrap();
    let session = titled_session(&notepad, "s-notepad", "README.md - Notepad");
    crate::usage::upsert_usage_session(&conn, &session).unwrap();

    let found = crate::usage_queries::search_usage_processes(&conn, "readme", 10).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].display_name, "Notepad");
    assert_eq!(found[0].tracked_app_id, "app-notepad");
}
