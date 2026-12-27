use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

/// Path of the debug log shared by every part of the app.
///
/// macOS keeps the well-known place (the menu bar app opens it). Elsewhere it
/// sits next to the state database: `/tmp` is shared with other users there.
pub fn log_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/tmp/gh-review-watcher.log")
    } else {
        crate::store::default_path().with_file_name("gh-review-watcher.log")
    }
}

/// Append one timestamped line to the debug log. Failures are ignored on purpose:
/// logging must never break polling or the UI.
pub fn log(msg: &str) {
    // Unit tests exercise code that logs; keep them out of the user's log file.
    if cfg!(test) {
        return;
    }
    let path = log_path();
    let open = || OpenOptions::new().create(true).append(true).open(&path);
    let file = open().or_else(|_| {
        // The first line of all may come before the state directory exists.
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        open()
    });
    if let Ok(mut f) = file {
        let now = chrono::Local::now().format("%H:%M:%S");
        let _ = writeln!(f, "[{now}] {msg}");
    }
}
