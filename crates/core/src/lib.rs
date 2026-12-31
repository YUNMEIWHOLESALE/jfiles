//! The core of JFiles. It knows nothing about any interface; every rule about touching the disk lives here and is tested here.
pub mod ai;
pub mod clean;
pub mod compare;
pub mod dup;
pub mod fsx;
pub mod lang;
pub mod ops;
pub mod peek;
pub mod recycle;
pub mod rename;
pub mod scan;
pub mod sense;
pub mod text;
pub mod when;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

/// The only link between background work and the interface: the numbers only grow, can be read at any time, and work can be stopped at any time.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub files_total: AtomicU64,
    pub bytes: AtomicU64,
    pub bytes_total: AtomicU64,
    pub cancel: AtomicBool,
    pub now: Mutex<String>,
}

impl Progress {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
    pub fn at(&self, what: &std::path::Path) {
        if let Ok(mut now) = self.now.lock() {
            *now = what.to_string_lossy().into_owned();
        }
    }
}

/// Where settings and undo records are kept.
pub fn data_dir() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("JFILES_DATA") {
        return dir.into();
    }
    let home = home();
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(Into::into).unwrap_or(home.join("AppData/Local"));
    #[cfg(target_os = "macos")]
    let base = home.join("Library/Application Support");
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME").map(Into::into).unwrap_or(home.join(".local/share"));
    let base: std::path::PathBuf = base;
    base.join("JFiles")
}

pub fn home() -> std::path::PathBuf {
    std::env::home_dir().unwrap_or_else(|| ".".into())
}

pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    if v >= 100.0 { format!("{v:.0} {}", UNITS[i]) } else { format!("{v:.1} {}", UNITS[i]) }
}
