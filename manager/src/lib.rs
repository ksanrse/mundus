//! Rust-часть Mundus Manager: `nsh package` линкует этот крейт в приложение,
//! а экраны из `ui/` импортируют его как `manager`.

mod activity;
mod boot;
mod bridge;
mod connectors;
mod data;
mod engine;
mod events;
mod host;
mod icon;
mod identity;
#[cfg(test)]
mod live_data_tests;
mod log;
mod node;
#[cfg(test)]
mod op_names;
mod probe;
mod report;

use nsh_core::prelude::*;

#[native_module("manager")]
fn native(registry: &mut Registry) {
    refuse_live_data();
    probe::install();
    check_engine_and_exit();
    registry.module::<host::Manager>();
}

/// То, что раньше было первыми строками `main`: ответ на `--build-info` и
/// отказ от переменных окружения, ведущих в живые данные. Раннер NSH зовёт
/// модуль до окна и до поиска Engine.
fn refuse_live_data() {
    if std::env::args().nth(1).as_deref() == Some("--build-info") {
        println!("{}", data_guard::BUILD_INFO);
        std::process::exit(0);
    }
    if let Err(refused) = data_guard::check_env_overrides() {
        eprintln!("{refused}");
        std::process::exit(1);
    }
}

/// `--check-engine`: смоук установщика. Только дождаться Engine и выйти,
/// не открывая окна.
fn check_engine_and_exit() {
    if !std::env::args().any(|argument| argument == "--check-engine") {
        return;
    }
    match boot::ensure_engine() {
        Ok(()) => {
            println!("Engine ready");
            std::process::exit(0);
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
