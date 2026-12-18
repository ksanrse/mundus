//! `manager.data.clean` — удаление одной строки «Хранилища» по явному
//! действию пользователя (кнопка «Очистить» за модалкой подтверждения).
//!
//! Границы те же, что у `quarantine::clear`: цель обязана быть либо прямым
//! потомком канонического каталога данных, либо каноническим package root;
//! symlink/junction как сама цель — отказ, reparse point внутри дерева — отказ.
//! База данных, состояние Engine, настройки и история активности не чистятся
//! никогда: их id нет в allowlist.

use super::quarantine::{contains_reparse_point, is_reparse_point};
use super::storage::{directory_bytes, full_breakdown};
use super::ManagerState;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Категории, которые пользователь может удалить через «Хранилище».
/// «Установленные приложения» чистятся только по частям: из категории
/// удаляется лишь `Apps`, каталог `Engine` с запущенной версией не трогаем.
const CLEANABLE: &[&str] = &[
    "backups",
    "packages",
    "updates",
    "file_index",
    "app_index",
    "legacy_quarantine",
    "installations",
    "cache",
    "logs",
    "tools",
];

/// id, которые выглядят как «дополнительные файлы» после презентации
/// (категория `other` разбивается в `additional_<n>` по одному файлу).
fn is_additional(id: &str) -> bool {
    id.starts_with("additional_")
}

pub(super) fn is_cleanable(id: &str) -> bool {
    CLEANABLE.contains(&id) || is_additional(id)
}

/// Пути, которые удалит очистка строки `id`: detail-пути категории из той же
/// выдачи, что видит страница. Для `installations` — только записи внутри
/// `Apps`, каталог `Engine` с запущенной версией не трогаем никогда.
fn resolve_targets(data_dir: &Path, package_root: &Path, id: &str) -> Result<Vec<PathBuf>, String> {
    if !is_cleanable(id) {
        return Err(format!("категория {id} не предназначена для очистки"));
    }
    // Cleanable rows never include the database category, so the kernel page
    // breakdown is irrelevant here and no parts are threaded through.
    let value = full_breakdown(data_dir, package_root, None);
    let category = value["categories"]
        .as_array()
        .and_then(|categories| {
            categories
                .iter()
                .find(|category| category["id"].as_str() == Some(id))
        })
        // Уже очищенная категория отсутствует из выдачи — это no-op, не ошибка:
        // UI может нажать «Очистить» повторно.
        .unwrap_or(&Value::Null);
    let details = category["detail"].as_array().cloned().unwrap_or_default();
    let canonical_local_dir0 =
        crate::data_dir::mundus_local_dir().and_then(|p| p.canonicalize().ok());
    let apps_roots: Vec<PathBuf> = [data_dir.join("Apps")]
        .into_iter()
        .chain(canonical_local_dir0.iter().map(|local| local.join("Apps")))
        .filter_map(|dir| std::fs::canonicalize(&dir).ok())
        .collect();
    let mut targets = Vec::new();
    for detail in details {
        let Some(path) = detail["path"].as_str().map(PathBuf::from) else {
            continue;
        };
        if id == "installations" {
            // Только записи внутри Apps (роуминг или локальный root); Engine
            // с запущенной версией не трогаем никогда.
            let inside_apps = apps_roots.iter().any(|apps| {
                path.canonicalize()
                    .ok()
                    .is_some_and(|p| p.starts_with(apps))
            });
            if inside_apps {
                targets.push(path);
            }
            continue;
        }
        targets.push(path);
    }
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    // Цель обязана быть записью одного из корней продукта: прямым потомком
    // каталога данных (роуминг или локальный), подкаталогом Apps либо самим
    // package root. Иначе — отказ, какой бы id ни прислал клиент.
    let canonical_data_dir = data_dir
        .canonicalize()
        .map_err(|e| format!("canonicalize data directory {data_dir:?}: {e}"))?;
    let canonical_local_dir =
        crate::data_dir::mundus_local_dir().and_then(|p| p.canonicalize().ok());
    let canonical_package_root = std::fs::canonicalize(package_root).ok();
    for target in &targets {
        let canonical = target
            .canonicalize()
            .map_err(|e| format!("canonicalize {target:?}: {e}"))?;
        let parent = canonical.parent().unwrap_or(&canonical);
        let direct_child = parent == canonical_data_dir
            || canonical_local_dir.as_deref() == Some(parent)
            || apps_roots.iter().any(|apps| apps.as_path() == parent);
        let is_package_root = canonical_package_root.as_deref() == Some(canonical.as_path());
        if !direct_child && !is_package_root {
            return Err(format!(
                "{target:?} не является записью каталога данных Mundus"
            ));
        }
    }
    Ok(targets)
}

/// Удалить одну validated-цель: symlink снимается как файл, реальный каталог —
/// только если внутри нет reparse point (не доверяем remove_dir_all чужим
/// деревьям, как в quarantine).
fn remove_target(path: &Path) -> Result<u64, String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|e| format!("stat {path:?}: {e}"))?;
    if is_reparse_point(&metadata) {
        // Как в quarantine: никаких ссылок/junction'ов, даже файловых —
        // пользователь разберёт их вручную.
        return Err(format!("{path:?} — ссылка на другой объект, не удаляю"));
    }
    if metadata.is_dir() {
        if contains_reparse_point(path)? {
            return Err(format!(
                "в {path:?} есть ссылки на другие каталоги — очистите вручную"
            ));
        }
        let freed = directory_bytes(path);
        std::fs::remove_dir_all(path).map_err(|e| format!("remove {path:?}: {e}"))?;
        Ok(freed)
    } else {
        let freed = metadata.len();
        std::fs::remove_file(path).map_err(|e| format!("remove {path:?}: {e}"))?;
        Ok(freed)
    }
}

/// Очистить строку `id` хранилища. Возвращает освобождённые байты;
/// пустая категория — Ok(0), не ошибка.
fn clean(data_dir: &Path, package_root: &Path, id: &str) -> Result<u64, String> {
    let targets = resolve_targets(data_dir, package_root, id)?;
    let mut freed = 0_u64;
    for target in targets {
        freed = freed.saturating_add(remove_target(&target)?);
    }
    Ok(freed)
}

impl ManagerState {
    /// Каталоги удаляются на блокирующем потоке — дерево в гигабайты не должно
    /// останавливать цикл запросов.
    pub async fn data_clean(&self, id: &str) -> Result<Value, String> {
        if id.is_empty() || id.len() > 128 {
            return Err("invalid-request".into());
        }
        // Storage описывает установленный продукт, даже когда RPC обслуживает
        // dev-движок: чистим тот же каталог, что и показываем.
        let data_dir = crate::data_dir::mundus_config_dir().map_err(|e| e.to_string())?;
        let package_root = data_dir.join("packages");
        let id = id.to_string();
        let freed = tokio::task::spawn_blocking(move || clean(&data_dir, &package_root, &id))
            .await
            .map_err(|e| e.to_string())??;
        Ok(json!({"freed_bytes": freed}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(dir: &Path, rel: &str, bytes: usize) -> PathBuf {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![0_u8; bytes]).unwrap();
        path
    }

    /// nextest даёт каждому тесту свой процесс: подменяем корни профиля, чтобы
    /// external-инвентарь не подхватывал реальную машину. На macOS корни
    /// профиля выводятся из HOME (~/Library/Application Support), а не из
    /// APPDATA/LOCALAPPDATA, поэтому HOME тоже подменяется — иначе clean()
    /// видит реальный каталог данных и удаляет настоящие файлы пользователя
    /// (случалось: тест снёс логи запущенного Engine).
    fn hermetic(root: &Path) {
        let roaming = root.join("roaming");
        let local = root.join("local");
        let home = root.join("home");
        std::fs::create_dir_all(&roaming).unwrap();
        std::fs::create_dir_all(&local).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("APPDATA", &roaming);
        std::env::set_var("LOCALAPPDATA", &local);
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", root.join("xdg-config"));
        std::env::set_var("XDG_DATA_HOME", root.join("xdg-data"));
    }

    #[test]
    fn clean_removes_only_the_named_category() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        hermetic(root);
        put(root, "logs/a.log", 100);
        put(root, "logs/nested/b.log", 24);
        put(root, "cache/icon.png", 10);
        put(root, "ark.db", 10);
        put(root, "backups/keep.db", 5);

        let freed = clean(root, &root.join("packages"), "logs").unwrap();
        assert_eq!(freed, 124);
        assert!(!root.join("logs").exists());
        assert!(root.join("ark.db").exists(), "database is never a target");
        assert!(root.join("cache").exists());
        assert!(root.join("backups").exists());
        // Повторный вызов — no-op, не ошибка.
        assert_eq!(clean(root, &root.join("packages"), "logs").unwrap(), 0);
    }

    #[test]
    fn protected_categories_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        hermetic(root);
        put(root, "ark.db", 10);
        put(root, "engine.lock.json", 10);
        put(root, "manager.json", 10);
        for id in [
            "database",
            "runtime_state",
            "settings",
            "usage_tracker",
            "objects",
        ] {
            assert!(
                clean(root, &root.join("packages"), id).is_err(),
                "{id} must be refused"
            );
        }
        assert!(root.join("ark.db").exists());
        assert!(root.join("engine.lock.json").exists());
    }

    #[test]
    fn installations_clean_never_touches_engine() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        hermetic(root);
        put(root, "Apps/hex/hex.exe", 64);
        put(root, "Engine/versions/0.11.0/mundus-engine.exe", 32);

        let freed = clean(root, &root.join("packages"), "installations").unwrap();
        assert_eq!(freed, 64, "only Apps content is removed");
        assert!(!root.join("Apps/hex").exists());
        assert!(
            root.join("Engine/versions/0.11.0/mundus-engine.exe")
                .exists(),
            "Engine versions stay"
        );
    }

    #[test]
    fn additional_files_clean_one_by_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        hermetic(root);
        put(root, "models/big.bin", 2048);
        put(root, "manual-backups/old.zip", 512);
        put(root, "ark.db", 10);

        // additional_<n> нумеруются заново после каждого удаления, поэтому оба
        // файла уйдут двумя вызовами additional_0.
        let first = clean(root, &root.join("packages"), "additional_0").unwrap();
        let second = clean(root, &root.join("packages"), "additional_0").unwrap();
        assert_eq!(first + second, 2048 + 512);
        assert!(root.join("ark.db").exists());
    }

    #[test]
    fn unknown_and_malformed_ids_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        hermetic(root);
        put(root, "ark.db", 10);
        for id in ["", "nope", "../ark.db", "database_file_0"] {
            assert!(
                clean(root, &root.join("packages"), id).is_err(),
                "{id:?} must be refused"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn clean_refuses_a_junction() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        hermetic(root);
        let real = root.join("real-target");
        std::fs::create_dir_all(&real).unwrap();
        put(&real, "payload.bin", 7);
        put(root, "logs/real.log", 10);
        // Junction внутри очищаемого дерева: remove_dir_all не должен резать чужие файлы.
        crate::test_links::link_dir(&real, &root.join("logs/inner")).expect("junction");
        assert!(clean(root, &root.join("packages"), "logs").is_err());
        assert!(real.join("payload.bin").exists());
        assert!(root.join("logs/real.log").exists());
    }
}
