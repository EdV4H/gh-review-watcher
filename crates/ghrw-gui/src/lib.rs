//! Window and tray icon for gh-review-watcher on Linux: a client of the
//! daemon, like the TUI and the macOS menu bar app.

pub mod board;
pub mod describe;
pub mod detail;
pub mod draft;
pub mod health;

#[cfg(target_os = "linux")]
pub mod ui;
