//! The Engine a test starts for itself.
//!
//! One process in a directory nothing else uses: the lock file it writes names
//! its pid, so a call made after that check is answered by this child and
//! never by an Engine someone else is running.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::engine::Engine;

/// How long the Engine may take to come up: a debug build on a loaded machine
/// needs seconds, and a hung process has to fail instead of waiting forever.
const STARTUP_ATTEMPTS: usize = 240;
const POLL: Duration = Duration::from_millis(250);

/// The Engine this test starts: its own process, its own directory.
///
/// Dropping it ends that process and removes the directory, so a failing
/// assertion cleans up exactly like a passing one. The lock file has to name
/// this child before the first call: an Engine someone else started would
/// otherwise answer with their history.
pub(super) struct RunningEngine {
    child: Child,
    data_dir: PathBuf,
}

impl RunningEngine {
    pub(super) fn start() -> Self {
        let data_dir = temp_data_dir();
        let exe = engine_exe();
        let mut command = Command::new(&exe);
        command
            .arg("--core-worker")
            .env("MUNDUS_DATA_DIR", &data_dir)
            // No LAN sync, no autostart registration, and no tracker: the spans
            // the test writes are the only usage this Engine will ever see.
            .env("MUNDUS_SKIP_SYNC", "1")
            .env("MUNDUS_TEST_MODE", "1")
            .env("MUNDUS_USAGE_TRACKER", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console of its own, and a process group of its own: the test
            // never shares a console with the Engine.
            command.creation_flags(0x00000200 | 0x08000000);
        }
        let child = command
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start {}: {error}", exe.display()));
        let mut running = Self { child, data_dir };
        running.await_ready();
        running
    }

    /// The client every call goes through: it reads this directory's lock file
    /// and nothing else.
    pub(super) fn engine(&self) -> Engine {
        Engine::new(Some(self.data_dir.clone()))
    }

    /// Waits for the lock file to name this child, and for the Engine to say
    /// it is ready — the pid first, so no read is ever aimed at a stranger.
    fn await_ready(&mut self) {
        let engine = self.engine();
        for _ in 0..STARTUP_ATTEMPTS {
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!(
                    "the Engine exited before it was ready ({status}); it logged: {}",
                    log_tail(&self.data_dir)
                );
            }
            if lock_pid(&self.data_dir) == Some(self.child.id())
                && engine
                    .status("health")
                    .is_ok_and(|health| health["status"] == "ready")
            {
                return;
            }
            std::thread::sleep(POLL);
        }
        panic!(
            "the Engine never reported ready; it logged: {}",
            log_tail(&self.data_dir)
        );
    }
}

impl Drop for RunningEngine {
    fn drop(&mut self) {
        // The handle is what makes the process this test's; killing it leaves
        // an Engine someone else runs untouched.
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

/// The Engine next to this crate's build tree, or the one the environment
/// names — the same override the Manager itself honours.
fn engine_exe() -> PathBuf {
    if let Some(path) = std::env::var_os("MUNDUS_ENGINE_PATH") {
        let path = PathBuf::from(path);
        data_guard::check_launch(&path).unwrap_or_else(|error| panic!("{error}"));
        return path;
    }
    let name = if cfg!(windows) {
        "mundus-engine.exe"
    } else {
        "mundus-engine"
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("target")
        .join("debug")
        .join(name);
    assert!(
        path.is_file(),
        "no Engine at {} — build one with `cargo build -p engine`",
        path.display()
    );
    data_guard::check_launch(&path).unwrap_or_else(|error| panic!("{error}"));
    path
}

/// A directory only this run uses: the Engine keeps its database, lock and
/// logs there, and no other data on the machine is read.
fn temp_data_dir() -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("mundus-report-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|error| panic!("cannot make {}: {error}", dir.display()));
    dir
}

/// The pid the Engine wrote into its lock file: the one thing that says this
/// directory is this child's.
fn lock_pid(data_dir: &Path) -> Option<u32> {
    let bytes = std::fs::read(data_dir.join("engine.lock.json")).ok()?;
    let lock: Value = serde_json::from_slice(&bytes).ok()?;
    u32::try_from(lock.get("pid")?.as_u64()?).ok()
}

/// What the Engine logged last, for a startup that failed where nobody can
/// read it.
fn log_tail(data_dir: &Path) -> String {
    let Ok(entries) = std::fs::read_dir(data_dir.join("logs")) else {
        return "no log".to_owned();
    };
    let newest = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .max_by_key(|(modified, _)| *modified);
    let text = newest
        .and_then(|(_, path)| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    let mut start = text.len().saturating_sub(1_500);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}
