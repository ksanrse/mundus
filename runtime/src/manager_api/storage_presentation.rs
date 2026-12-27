//! Explain the files from the inventory without exposing paths as UI labels.
use serde_json::{json, Value};
use std::path::Path;

fn expand_details(category: &mut Value, id: &str) {
    let Some(details) = category["detail"].as_array_mut() else {
        return;
    };
    let mut expanded = Vec::new();
    for detail in details.drain(..) {
        let path = detail["path"].as_str().map(Path::new);
        let split = path.is_some_and(|path| {
            id == "installations" && path.file_name().is_some_and(|name| name == "Apps")
        });
        if split {
            if let Some(entries) = path.and_then(|path| std::fs::read_dir(path).ok()) {
                for entry in entries.flatten() {
                    expanded.push(json!({"path":entry.path(), "bytes":super::entry_bytes(&entry)}));
                }
                continue;
            }
        }
        expanded.push(detail);
    }
    *details = expanded;
}

/// Leftovers of retired features and of the old plugin/extension system: the
/// Storage page names them so a row says what it is, and the startup legacy
/// sweep (`crate::legacy_sweep`) removes them without a button.
/// Purpose text for the manual-backups row; kept in a const so the match
/// arm stays within the 100-column line guard.
const MANUAL_BACKUPS_PURPOSE: &str =
    "Старый каталог ручных копий до появления ротации — удаляется автоматически при запуске.";

fn legacy_purpose(name: &str) -> Option<&'static str> {
    match name {
        "dictation"
        | "dictation-config.json"
        | "dictation-config.json.bak"
        | "dictation-gpui-panic.log"
        | "dictation-gpui-diagnostics.log"
        | "dictation-stats.json" => {
            Some("Устаревшие данные отключённой диктовки — удаляются автоматически при запуске.")
        }
        "benchmarks" => {
            Some("Старые результаты ручных бенчмарков — удаляются автоматически при запуске.")
        }
        "manual-backups" => Some(MANUAL_BACKUPS_PURPOSE),
        "plugins-autostart.json" | "plugins-releases.json" => {
            Some("Остатки старой системы плагинов — удаляются автоматически при запуске.")
        }
        "extensions" | "extensions-data" | "extensions-backups" | "extensions-tmp" => {
            Some("Остатки старой системы расширений — удаляются автоматически при запуске.")
        }
        _ => None,
    }
}

fn purpose(id: &str) -> &'static str {
    match id {
        "database" => {
            "Задачи, проекты и другие объекты Mundus Core, история изменений и журнал SQLite."
        }
        "backups" => "Снимки базы для восстановления данных после сбоя или миграции.",
        "tools" => "Исполняемые файлы и библиотеки, которые ставятся вместе с приложениями.",
        "packages" => "Код, ресурсы и сохранённые версии интеграций Mundus.",
        "updates" => "Скачанные установщики и архивы для обновления приложений.",
        "file_index" => "Индекс имён и расположений файлов ускоряет поиск на компьютере.",
        "app_index" => "Список установленных приложений для поиска и запуска.",
        "legacy_quarantine" => {
            "Данные предыдущих версий, отложенные во время перехода на новый формат."
        }
        "installations" => "Программы Mundus и установленные через него приложения.",
        "cache" => "Повторно используемые значки и временные ресурсы интерфейса.",
        "logs" => "Диагностика работы, отчёты о сбоях и материалы для поддержки.",
        "settings" => "Выбранная тема, параметры браузера и интерфейса.",
        "runtime_state" => "Идентификатор устройства, контроль запуска Engine и совместимость API.",
        "objects" => "Сохранённые объекты, их свойства и индексы SQLite.",
        "usage_tracker" => "История активности приложений и её индексы.",
        "types" => "Описание типов записей и их полей.",
        "sync" => "Состояние синхронизации с другими устройствами.",
        "migrations" => "Какие обновления базы данных уже применены.",
        "links" => "Связи между записями.",
        "local_state" => "Локальные отметки записей на этом компьютере.",
        "ark_tables" => "Внутренние журналы изменений и счётчики данных Mundus Core.",
        "legacy_tables" => {
            "Таблица с нечитаемым именем из прежней версии; на текущие данные не влияет."
        }
        "free_pages" => "Свободные страницы внутри файла базы — переиспользуются по мере записи.",
        "file_reserve" | "database_file" => "Нераспределённое место в файле базы данных.",
        "table" => "Внутренняя таблица базы данных.",
        "search_index" => "Полнотекстовый индекс для поиска по сохранённым объектам.",
        "schema" => "Служебные таблицы SQLite, определения типов и данные синхронизации.",
        _ => "Файл присутствует в каталоге Mundus, но его назначение не зарегистрировано в Engine.",
    }
}

/// A human name for a leftover of a retired feature: the raw file name is
/// meaningless to the user («Файл «dictation»»), what it IS is not.
fn legacy_label(name: &str) -> Option<&'static str> {
    match name {
        "dictation" => Some("Отключённая диктовка"),
        n if n.starts_with("dictation-") => Some("Отключённая диктовка"),
        "benchmarks" => Some("Старые бенчмарки"),
        "manual-backups" => Some("Старые ручные копии"),
        "plugins-autostart.json" | "plugins-releases.json" => Some("Остатки системы плагинов"),
        "extensions" | "extensions-data" | "extensions-backups" | "extensions-tmp" => {
            Some("Остатки системы расширений")
        }
        _ => None,
    }
}

fn file_label(path: &Path, category: &str) -> String {
    if let Some(label) = provenance::sqlite_label(path) {
        return label;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if category == "installations" {
        if let Some(app) = crate::native_apps::NATIVE_APPS
            .iter()
            .find(|app| app.id == name)
        {
            return app.name.into();
        }
    }
    let label = match name.as_ref() {
        "ark.db" => "Основная база Mundus Core",
        "ark.db-wal" | "ark.db-journal" => "Журнал незавершённых изменений базы",
        "ark.db-shm" => "Координация доступа к базе",
        "backups" => "Снимки основной базы",
        "Apps" => "Установленные приложения Mundus",
        "Engine" => "Mundus Engine",
        "Mundus Manager.app" => "Mundus Manager",
        "Mundus Manager" | "manager.json" => "Параметры интерфейса Manager",
        "packages" => "Хранилище интеграций",
        "updates" => "Архивы обновлений",
        "logs" => "Журналы работы Engine и приложений",
        "crashes" => "Отчёты о сбоях",
        "support-bundles" => "Диагностические архивы для поддержки",
        "app-icons" | "icon-cache" | "icons" => "Значки установленных приложений",
        "cache" | "Mundus" if category == "cache" => "Кеш ресурсов Mundus",
        "appearance-settings.json" => "Тема и оформление приложений",
        "browser.json" => "Параметры встроенного браузера",
        "mundus-device-id.txt" => "Идентификатор устройства для синхронизации",
        "protocol-usage.json" => "Сведения о версиях API клиентов",
        "engine-supervisor-state.json" => "Состояние фонового Engine",
        "engine-supervisor-control.json" => "Команды управления фонового Engine",
        "engine.lock.json" => "Подключение приложений к Engine",
        "mundus-migration.json" => "Результат перехода на новую версию",
        "legacy-quarantine" => "Файлы предыдущей версии Mundus",
        _ if name.contains("singleton") => "Защита от одновременного запуска Engine",
        _ if name.contains("supervisor.lock") => "Координация фонового процесса Engine",
        _ if name.starts_with("file-index.db") => "Поисковый индекс файлов",
        _ if name.starts_with("app-index.db") => "Поисковый индекс приложений",
        "tools" => "Внешние инструменты",
        _ => "Прочие данные",
    };
    if let Some(human) = legacy_label(&name) {
        return human.to_owned();
    }
    label.into()
}

pub(super) fn describe(value: &mut Value, db_parts: Option<&Value>) {
    provenance::database_breakdown(value, db_parts);
    let Some(categories) = value["categories"].as_array_mut() else {
        return;
    };
    for category in categories.iter_mut() {
        let id = category["id"].as_str().unwrap_or_default().to_owned();
        category["description"] = json!(purpose(&id));
        // Какие строки «Хранилища» можно удалить кнопкой «Очистить» — решает
        // allowlist очистки, а не страница.
        category["cleanable"] = json!(crate::manager_api::storage_clean::is_cleanable(&id));
        expand_details(category, &id);
        if let Some(details) = category["detail"].as_array_mut() {
            for detail in details {
                if let Some(path) = detail["path"].as_str().map(std::path::PathBuf::from) {
                    detail["label"] = json!(file_label(&path, &id));
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    detail["description"] = json!(name
                        .as_deref()
                        .and_then(legacy_purpose)
                        .unwrap_or_else(|| purpose(&id)));
                } else if detail.get("description").is_none() {
                    let detail_id = detail["id"].as_str().unwrap_or_default();
                    detail["description"] =
                        json!(legacy_purpose(detail_id).unwrap_or_else(|| purpose(detail_id)));
                }
            }
        }
    }
    // Unregistered files are named individually instead of hiding behind "Other".
    if let Some(index) = categories
        .iter()
        .position(|category| category["id"] == "other")
    {
        let other = categories.remove(index);
        if let Some(details) = other["detail"].as_array() {
            for (index, detail) in details.iter().enumerate() {
                categories.push(json!({
                    "id": format!("additional_{index}"), "label": detail["label"],
                    "description": detail["description"], "bytes": detail["bytes"],
                    "detail": [detail]
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_files_explain_their_purpose_instead_of_a_path() {
        let dev_path = "/data/mundus-device-id.txt";
        let mut value = json!({"categories":[
            {"id":"runtime_state", "detail":[{"path": dev_path, "bytes":16}]}
        ]});
        describe(&mut value, None);
        assert_eq!(
            value["categories"][0]["detail"][0]["label"],
            "Идентификатор устройства для синхронизации"
        );
    }

    #[test]
    fn visible_fields_never_use_paths_or_other_as_a_placeholder() {
        let app_path = "/private/data/appearance-settings.json";
        let schema_label = "Структура и служебные таблицы";
        let mut value = json!({"categories":[
            {"id":"other", "bytes":7, "detail":[{"path":"/private/data/extra.bin", "bytes":7}]},
            {"id":"settings", "detail":[{"path": app_path, "bytes":12}]},
            {"id":"database", "detail":[{"id":"schema", "label": schema_label, "bytes":123}]}
        ]});
        describe(&mut value, None);
        assert!(!value["categories"]
            .as_array()
            .unwrap()
            .iter()
            .any(|category| category["id"] == "other"));
        fn visible(value: &Value) {
            match value {
                Value::Object(fields) => {
                    for (key, value) in fields {
                        if key == "label" || key == "description" {
                            let text = value.as_str().unwrap();
                            assert!(!text.contains("/private"));
                            assert!(!text.contains("Прочее"));
                            assert!(!text.is_empty());
                        } else if key != "path" {
                            visible(value);
                        }
                    }
                }
                Value::Array(values) => {
                    for value in values {
                        visible(value);
                    }
                }
                _ => {}
            }
        }
        visible(&value);
    }
}

#[path = "storage_provenance.rs"]
mod provenance;
