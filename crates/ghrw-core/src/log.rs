use std::fs::OpenOptions;
use std::io::Write;

/// Path of the debug log shared by every part of the app.
pub const LOG_PATH: &str = "/tmp/gh-review-watcher.log";

/// Append one timestamped line to the debug log. Failures are ignored on purpose:
/// logging must never break polling or the UI.
pub fn log(msg: &str) {
    // Unit tests exercise code that logs; keep them out of the user's log file.
    if cfg!(test) {
        return;
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(LOG_PATH) {
        let now = chrono::Local::now().format("%H:%M:%S");
        let _ = writeln!(f, "[{now}] {msg}");
    }
}
