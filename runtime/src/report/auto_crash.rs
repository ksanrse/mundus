//! Авто-отчёт о краше при старте Engine (MNDS-13).
//!
//! Прошлый запуск мог упасть: `crash_reporter` оставил
//! `<data_dir>/crashes/panic-*.log`. Следующий запуск сам отправляет такой файл
//! на приёмник — человек не должен нажимать «Сообщить об ошибке», чтобы о
//! падении узнали.
//!
//! Отчёт уходит один раз: после успешной отправки рядом с panic-файлом
//! появляется `<имя>.handled`, и больше этот файл не трогается. Неудачная
//! отправка флага не ставит — файл попробует уйти при следующем старте.
//!
//! Отправка идёт фоном (`tokio::spawn`): сеть не задерживает старт Engine, а
//! `deliver` в тестах подменяется заглушкой.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{crash_report_logs, payload_with_logs, Report, Window, MAX_TITLE_CHARS};

/// Флаг «этот файл уже отправлен» рядом с panic-файлом.
const HANDLED_SUFFIX: &str = ".handled";
/// Сколько падений разбираем за один старт: пачка репортов интереснее только
/// приёмнику, а старт не должен тонуть в сети.
const MAX_PENDING: usize = 5;
/// Краткое описание: всё остальное — в заголовке и логах.
const CRASH_DESCRIPTION: &str = "Автоматический отчёт о сбое при запуске";
/// Заголовок тикета, когда panic-файл пуст: лучше такой, чем ни одного отчёта.
const FALLBACK_TITLE: &str = "Движок упал при запуске";
/// Начало первой строки panic-файла, которую пишет `crash_reporter` этой
/// сборки. Файл, начатый иначе, оставила другая установка или другое поколение
/// движка: папка `crashes/` переживает обновление, и такой файл никогда не
/// станет падением этой сборки (MNDS-39, MNDS-40).
const CRASH_HEADER: &str = "mundus-engine v";

/// Запускает разбор прошлых падений в фоне: старт Engine ждать сеть не должен.
pub fn spawn(data_dir: PathBuf) {
    tokio::spawn(async move {
        sweep(&data_dir, |body| async move { super::deliver(&body).await }).await;
    });
}

/// Разбирает непомеченные падения по очереди. `send` — путь отчёта на приёмник:
/// настоящий POST в жизни, заглушка в тестах.
pub(super) async fn sweep<F, Fut>(data_dir: &Path, send: F)
where
    F: Fn(Value) -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    for path in pending(data_dir) {
        let name = file_name(&path);
        let body = body_for(data_dir, &path, Utc::now());
        match send(body).await {
            Ok(_) => {
                if let Err(error) = mark_handled(&path) {
                    tracing::warn!(
                        crash = %name,
                        error = %error,
                        "crash report sent, mark not written"
                    );
                }
                tracing::info!(crash = %name, "crash report submitted");
            }
            // Флага нет: файл остался непомеченным и уйдёт при следующем старте.
            Err(error) => tracing::warn!(
                crash = %name,
                error = %error,
                "crash report not submitted"
            ),
        }
    }
}

/// Непомеченные падения этой сборки, от старых к новым. Имена начинаются с
/// отметки времени, поэтому текстовая сортировка и есть хронология; берём
/// свежие.
pub(super) fn pending(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(data_dir.join("crashes")) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_panic_log(path) && !handled(path).exists())
        .filter(|path| written_by_this_engine(path))
        .collect();
    files.sort();
    let keep = files.len().saturating_sub(MAX_PENDING);
    files.split_off(keep)
}

fn is_panic_log(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("panic-") && name.ends_with(".log"))
}

/// Первая строка файла — версия движка, который упал. Чужой заголовок значит,
/// что падение оставила не эта сборка: отчёт о нём — тикет о сбое, которого не
/// было, с чужим именем и логами сегодняшнего запуска.
fn written_by_this_engine(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|body| body.lines().next().map(str::trim).map(str::to_owned))
        .is_some_and(|line| line.starts_with(CRASH_HEADER))
}

/// `<panic-….log>.handled`.
fn handled(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(HANDLED_SUFFIX);
    PathBuf::from(name)
}

fn mark_handled(path: &Path) -> std::io::Result<()> {
    std::fs::write(handled(path), "sent\n")
}

/// Тело отчёта о падении: тот же payload, что у ручного отчёта, но окно — час
/// до краша и логи именно этого panic-файла.
pub(super) fn body_for(data_dir: &Path, crash: &Path, now: DateTime<Utc>) -> Value {
    let body = std::fs::read_to_string(crash).unwrap_or_default();
    let request = Report {
        kind: "crash",
        title: title(&body),
        description: CRASH_DESCRIPTION.to_owned(),
        window: Window::Hour1,
    };
    payload_with_logs(
        data_dir,
        &request,
        now,
        Some(crash_report_logs(data_dir, crash, now)),
    )
}

/// Первая строка panic-файла как заголовок тикета: в ней версия сборки и то,
/// что случилось. Длиннее приёмник не примет.
pub(super) fn title(body: &str) -> String {
    let line = body.lines().next().unwrap_or_default().trim();
    let line = if line.is_empty() {
        FALLBACK_TITLE
    } else {
        line
    };
    line.chars().take(MAX_TITLE_CHARS).collect()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("panic.log")
        .to_owned()
}
