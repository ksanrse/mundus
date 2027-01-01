//! Мост для окна импорта из Obsidian: обнаружение хранилищ, выбор папки,
//! сканирование, запуск импорта и фоновый опрос прогресса.
//! Вся работа с файлами хранилища и базой идёт в Engine (`import.obsidian.*`),
//! здесь — только потоки вызова RPC, опрос статуса и системный выбор папки.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::engine::{self, Engine};
use crate::events::Events;

pub const COMMANDS: &[&str] = &[
    "obsidian.vaults",
    "obsidian.pickFolder",
    "obsidian.scan",
    "obsidian.run",
    "obsidian.cancel",
    "obsidian.reset",
];

pub fn initial_state() -> Value {
    json!({
        "vaults": [],
        "vaultsLoaded": false,
        "picking": false,
        "pickedPath": "",
        "scanState": "idle",
        "scanError": Value::Null,
        "scan": Value::Null,
        "job": {
            "jobId": "",
            "status": "idle",
            "phase": "",
            "current": 0,
            "total": 0,
            "currentFile": "",
            "report": Value::Null,
            "error": Value::Null,
        }
    })
}

pub fn ask(command: &str, args: &Value, context: Events, state: Arc<Mutex<Value>>) {
    match command {
        "obsidian.vaults" => fetch_vaults(context, state),
        "obsidian.pickFolder" => pick_folder(context, state),
        "obsidian.scan" => {
            let path = args
                .get("vaultPath")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned();
            if !path.is_empty() {
                run_scan(path, context, state);
            }
        }
        "obsidian.run" => run_import(args.clone(), context, state),
        "obsidian.cancel" => cancel_import(context, state),
        "obsidian.reset" => reset_state(&context, &state),
        _ => {}
    }
}

fn fetch_vaults(context: Events, state: Arc<Mutex<Value>>) {
    std::thread::spawn(move || {
        let vaults = match Engine::new(engine::data_dir()).rpc("import.obsidian.vaults", json!({}))
        {
            Ok(data) => data
                .get("vaults")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new())),
            Err(_) => Value::Array(Vec::new()),
        };
        patch(&context, &state, |obs| {
            obs["vaults"] = vaults;
            obs["vaultsLoaded"] = json!(true);
        });
    });
}

fn pick_folder(context: Events, state: Arc<Mutex<Value>>) {
    patch(&context, &state, |obs| {
        obs["picking"] = json!(true);
    });
    std::thread::spawn(move || {
        let picked = native_pick_folder();
        patch(&context, &state, |obs| {
            obs["picking"] = json!(false);
            if let Some(ref p) = picked {
                obs["pickedPath"] = json!(p);
            }
        });
        if let Some(path) = picked {
            run_scan(path, context, state);
        }
    });
}

fn run_scan(vault_path: String, context: Events, state: Arc<Mutex<Value>>) {
    patch(&context, &state, |obs| {
        obs["pickedPath"] = json!(vault_path);
        obs["scanState"] = json!("loading");
        obs["scanError"] = Value::Null;
    });
    std::thread::spawn(move || {
        let res = Engine::new(engine::data_dir())
            .rpc("import.obsidian.scan", json!({ "vaultPath": vault_path }));
        match res {
            Ok(plan) => patch(&context, &state, |obs| {
                obs["scanState"] = json!("ready");
                obs["scanError"] = Value::Null;
                obs["scan"] = plan;
            }),
            Err(err) => patch(&context, &state, |obs| {
                obs["scanState"] = json!("error");
                obs["scanError"] = json!(err);
            }),
        }
    });
}

fn run_import(params: Value, context: Events, state: Arc<Mutex<Value>>) {
    patch(&context, &state, |obs| {
        obs["job"] = json!({
            "jobId": "",
            "status": "running",
            "phase": "starting",
            "current": 0,
            "total": 0,
            "currentFile": "",
            "report": Value::Null,
            "error": Value::Null,
        });
    });
    std::thread::spawn(move || {
        let eng = Engine::new(engine::data_dir());
        if let Err(err) = eng.rpc("import.obsidian.run", params) {
            patch(&context, &state, |obs| {
                obs["job"]["status"] = json!("error");
                obs["job"]["error"] = json!(err);
            });
            return;
        }
        loop {
            std::thread::sleep(Duration::from_millis(250));
            match eng.rpc("import.obsidian.status", json!({})) {
                Ok(status) => {
                    let done = matches!(
                        status.get("status").and_then(Value::as_str),
                        Some("done" | "error" | "cancelled" | "idle")
                    );
                    patch(&context, &state, |obs| {
                        obs["job"] = status;
                    });
                    if done {
                        break;
                    }
                }
                Err(err) => {
                    patch(&context, &state, |obs| {
                        obs["job"]["status"] = json!("error");
                        obs["job"]["error"] = json!(err);
                    });
                    break;
                }
            }
        }
    });
}

fn cancel_import(context: Events, state: Arc<Mutex<Value>>) {
    std::thread::spawn(move || {
        let _ = Engine::new(engine::data_dir()).rpc("import.obsidian.cancel", json!({}));
        if let Ok(status) = Engine::new(engine::data_dir()).rpc("import.obsidian.status", json!({}))
        {
            patch(&context, &state, |obs| {
                obs["job"] = status;
            });
        }
    });
}

fn reset_state(context: &Events, state: &Arc<Mutex<Value>>) {
    patch(context, state, |obs| {
        let vaults = obs.get("vaults").cloned().unwrap_or_else(|| json!([]));
        let loaded = obs
            .get("vaultsLoaded")
            .cloned()
            .unwrap_or(Value::Bool(false));
        *obs = initial_state();
        obs["vaults"] = vaults;
        obs["vaultsLoaded"] = loaded;
    });
}

fn patch(context: &Events, state: &Arc<Mutex<Value>>, update: impl FnOnce(&mut Value)) {
    let Ok(mut guard) = state.lock() else {
        return;
    };
    if !guard.get("obsidianImport").is_some_and(Value::is_object) {
        if let Some(root) = guard.as_object_mut() {
            root.insert("obsidianImport".into(), initial_state());
        }
    }
    if let Some(obs) = guard.get_mut("obsidianImport") {
        update(obs);
    }
    context.emit("state", guard.clone());
}

fn native_pick_folder() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("osascript")
            .args([
                "-e",
                "POSIX path of (choose folder with prompt \"Выберите папку хранилища Obsidian\")",
            ])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout)
            .trim()
            .trim_end_matches('/')
            .to_owned();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
    #[cfg(target_os = "windows")]
    {
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.FolderBrowserDialog
$dlg.Description = 'Выберите папку хранилища Obsidian'
if ($dlg.ShowDialog() -eq 'OK') { [Console]::Out.Write($dlg.SelectedPath) }
"#;
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let out = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--directory",
                "--title=Выберите папку хранилища Obsidian",
            ])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}
