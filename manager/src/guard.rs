//! Единственная граница между пробной сборкой и живыми данными пользователя.
//!
//! Отладочная сборка (`cargo test`, `nsh test`, `nsh dev`, `nsh run`) и пробный
//! запуск (`MUNDUS_PROBE_OFFSCREEN`) поднимают мост только к временному Engine.
//! Без этого поиск по папкам находит живой Engine и локальный узел, и нажатия
//! из тестов меняют настройки пользователя. Релизная сборка не ограничена.

use std::{
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

/// Можно ли этому процессу идти в Engine. Зовётся до первого обращения к нему.
pub fn check() -> Result<(), String> {
    let probe = std::env::var_os("MUNDUS_PROBE_OFFSCREEN").is_some();
    if !cfg!(debug_assertions) && !probe {
        return Ok(());
    }
    let temp = [PathBuf::from("/private/tmp"), std::env::temp_dir()];
    check_sandbox(|name| std::env::var_os(name), &temp)
}

/// Всё, откуда ищутся lock-файлы Engine и узла, должно лежать во временной
/// папке: `MUNDUS_DATA_DIR` задан явно, остальные запасные пути выводятся из
/// `HOME`.
fn check_sandbox(var: impl Fn(&str) -> Option<OsString>, temp: &[PathBuf]) -> Result<(), String> {
    let path = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let data = path("MUNDUS_DATA_DIR").ok_or("MUNDUS_DATA_DIR is not set")?;
    let home = path("HOME").ok_or("HOME is not set")?;
    if is_live(&resolve(&data)) {
        return Err(format!("{} is a live data dir", data.display()));
    }
    if !data.join("engine.lock.json").is_file() {
        return Err(format!("no engine.lock.json in {}", data.display()));
    }
    let support = home.join("Library").join("Application Support");
    let mut reachable = vec![
        data.join("engine.lock.json"),
        data,
        home.join(".local").join("share").join("mundus-server"),
        support.join("Mundus"),
        support.join("Kosmos"),
        home,
    ];
    reachable.extend(path("KOSMOS_DATA_DIR"));
    reachable.extend(path("XDG_DATA_HOME"));
    for place in reachable {
        let real = resolve(&place);
        if !temp.iter().any(|root| real.starts_with(resolve(root))) {
            return Err(format!("{} leads outside temp", place.display()));
        }
    }
    Ok(())
}

/// Путь без ссылок: хвост, которого ещё нет на диске, дописывается как есть.
fn resolve(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|base| {
            let real = base.canonicalize().ok()?;
            Some(real.join(path.strip_prefix(base).ok()?))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// Живые папки данных приложения и всё внутри них.
fn is_live(path: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    parts.windows(3).any(|three| {
        three[0] == "library"
            && three[1] == "application support"
            && (three[2] == "mundus" || three[2] == "kosmos")
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Свежая папка `root/{temp,outside}` с lock-файлом в обеих.
    fn sandbox(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("manager-guard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["temp/data", "temp/home", "outside/data"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for dir in ["temp/data", "outside/data"] {
            std::fs::write(root.join(dir).join("engine.lock.json"), "{}").unwrap();
        }
        root
    }

    fn run(root: &Path, data: Option<PathBuf>) -> Result<(), String> {
        let home = root.join("temp/home");
        check_sandbox(
            |name| match name {
                "MUNDUS_DATA_DIR" => data.clone().map(PathBuf::into_os_string),
                "HOME" => Some(home.clone().into_os_string()),
                _ => None,
            },
            &[root.join("temp")],
        )
    }

    #[test]
    fn refuses_without_an_explicit_data_dir() {
        let root = sandbox("unset");
        assert_eq!(run(&root, None), Err("MUNDUS_DATA_DIR is not set".into()));
        assert!(run(&root, Some(PathBuf::new())).is_err());
    }

    #[test]
    fn refuses_a_dir_without_a_lock_or_outside_temp() {
        let root = sandbox("outside");
        assert!(run(&root, Some(root.join("temp/home"))).is_err());
        assert!(run(&root, Some(root.join("outside/data"))).is_err());
        assert_eq!(run(&root, Some(root.join("temp/data"))), Ok(()));
    }

    #[test]
    fn refuses_live_dirs_even_through_a_link() {
        let root = sandbox("live");
        for app in ["Mundus", "Kosmos"] {
            let live = root.join("temp/Library/Application Support").join(app);
            std::fs::create_dir_all(&live).unwrap();
            std::fs::write(live.join("engine.lock.json"), "{}").unwrap();
            let link = root.join("temp").join(app);
            std::os::unix::fs::symlink(&live, &link).unwrap();
            for dir in [live, link] {
                assert!(run(&root, Some(dir)).unwrap_err().contains("live data dir"));
            }
        }
    }

    #[test]
    fn refuses_a_home_that_leads_to_a_real_node() {
        let root = sandbox("node");
        std::os::unix::fs::symlink(root.join("outside"), root.join("temp/home/.local")).unwrap();
        assert!(run(&root, Some(root.join("temp/data"))).is_err());
    }
}
