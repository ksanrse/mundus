//! Единственный шов между Rust и экранами: `Manager` из модуля "manager".

use std::cell::RefCell;

use nsh_core::prelude::*;
use nsh_core::JsonValue;

use crate::bridge::Bridge;
use crate::events::{Events, Heard};

thread_local! {
    /// Мост живёт на потоке движка: туда приходит каждая команда.
    static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
    /// Пуст, пока экраны ждут на нём.
    static HEARD: RefCell<Option<Heard>> = const { RefCell::new(None) };
}

/// Больше за один ход не отдаём.
const BATCH: usize = 256;

/// Ядро Mundus Manager: всё, что он спрашивает у Engine и у системы.
#[module]
pub struct Manager;

#[module]
impl Manager {
    /// Поднимает мост и отдаёт состояние для первого кадра. `None` — моста
    /// нет, страницы остаются на демо-значениях.
    pub fn start() -> Option<JsonValue> {
        // Тесты экранов (`nsh test`) линкуют этот модуль и идут на
        // демо-значениях: отладочная сборка ищет Engine, только когда папку
        // назвали явно. Живые данные закрывает `data_guard`, не это.
        if cfg!(debug_assertions) && std::env::var_os("MUNDUS_DATA_DIR").is_none() {
            eprintln!("bridge: not started: MUNDUS_DATA_DIR is not set");
            return None;
        }
        crate::probe::mark("bridge start");
        let (events, heard) = Events::channel();
        let bridge = Bridge::new(events);
        let snapshot = bridge.snapshot();
        BRIDGE.set(Some(bridge));
        HEARD.set(Some(heard));
        crate::icon::apply_saved_app_icon();
        Some(snapshot)
    }

    /// Ждёт следующую пачку событий `[имя, данные]`. Пусто — моста нет.
    pub async fn next_events() -> Vec<JsonValue> {
        let Some(mut heard) = HEARD.take() else {
            return Vec::new();
        };
        let mut batch = Vec::new();
        heard.recv_many(&mut batch, BATCH).await;
        HEARD.with_borrow_mut(|place| {
            // Мост, поднятый заново за это время, уже положил свою очередь.
            place.get_or_insert(heard);
        });
        batch
            .into_iter()
            .map(|(name, data)| JsonValue::from(vec![JsonValue::from(name), data]))
            .collect()
    }

    /// Одна команда со страницы.
    pub fn command(name: String, args: JsonValue) {
        BRIDGE.with_borrow_mut(|bridge| {
            if let Some(bridge) = bridge {
                bridge.command(&name, &args);
            }
        });
    }
}
