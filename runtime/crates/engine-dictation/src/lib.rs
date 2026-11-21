#![cfg_attr(test, allow(clippy::unwrap_used))]
#![cfg_attr(any(test, feature = "test-support", not(windows)), allow(dead_code))]
#![allow(
    clippy::collapsible_if,
    clippy::derivable_impls,
    clippy::explicit_auto_deref,
    clippy::len_without_is_empty,
    clippy::manual_is_multiple_of,
    clippy::map_entry,
    clippy::needless_borrow,
    clippy::needless_match,
    clippy::needless_question_mark,
    clippy::needless_return,
    clippy::new_ret_no_self,
    clippy::new_without_default,
    clippy::question_mark,
    clippy::redundant_closure,
    clippy::redundant_locals,
    clippy::result_large_err,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::unnecessary_lazy_evaluations
)]

#[allow(unused_imports)]
pub(crate) use engine_base::{brand, data_dir, file_hash, process_tree};

pub mod audio_duck;
pub mod config;
pub mod hex;
pub mod host;
#[cfg(windows)]
pub mod hotkey_hook;
pub mod inject;
#[cfg(target_os = "macos")]
pub mod macos_native;
pub mod native_capture;
#[cfg(windows)]
mod native_capture_windows;
pub mod pill_frame;
pub mod pill_scope;
pub mod stats;

pub use config::{
    config_path, data_dir, load, save, DictationConfig, InjectMode, TriggerMode, CONFIG_FILENAME,
};
pub use host::{
    handle_dictation_op, handle_engine_trigger, route_trigger_event, DictationHost,
    DictationResponse, DictationStateName,
};
