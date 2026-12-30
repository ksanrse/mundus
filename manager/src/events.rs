//! Куда уходит то, что хочет сказать Rust: очередь `[имя, данные]`, которую
//! экраны разбирают через `Manager.nextEvents`. Отправлять можно из любого
//! потока.

use serde_json::Value;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

#[derive(Clone)]
pub struct Events(UnboundedSender<(String, Value)>);

pub type Heard = UnboundedReceiver<(String, Value)>;

impl Events {
    pub fn channel() -> (Self, Heard) {
        let (sender, receiver) = unbounded_channel();
        (Self(sender), receiver)
    }

    /// Экраны ушли — слушать некому, и терять нечего.
    pub fn emit(&self, name: &str, data: Value) {
        let _ = self.0.send((name.to_owned(), data));
    }

    /// Очередь некому читать: фоновым опросам пора остановиться.
    pub fn closed(&self) -> bool {
        self.0.is_closed()
    }
}
