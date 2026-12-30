//! Rust-часть Mundus Manager: `nsh package` линкует этот крейт в приложение,
//! а экраны из `ui/` импортируют его как `manager`.

mod activity;
mod boot;
mod bridge;
mod connectors;
mod data;
mod engine;
mod events;
mod guard;
mod host;
mod icon;
mod identity;
mod log;
mod node;
#[cfg(test)]
mod op_names;
mod probe;
mod report;

use nsh_core::prelude::*;

#[native_module("manager")]
fn native(registry: &mut Registry) {
    probe::install();
    check_engine_and_exit();
    registry.module::<host::Manager>();
}

/// `--check-engine`: смоук установщика. Только дождаться Engine и выйти,
/// не открывая окна.
fn check_engine_and_exit() {
    if !std::env::args().any(|argument| argument == "--check-engine") {
        return;
    }
    match guard::check().and_then(|()| boot::ensure_engine()) {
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
