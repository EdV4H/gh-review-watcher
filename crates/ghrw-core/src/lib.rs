//! UI-independent core of gh-review-watcher.
//!
//! Fetches PRs through the `gh` CLI ([`github`]), decides their status
//! ([`status`]), loads the config, expands hook templates,
//! decides which hooks a poll should run ([`poll`]), and drives the polling
//! loop ([`watcher`]). Frontends such as the TUI only render what this crate
//! reports and send user actions back.

pub mod action;
pub mod config;
pub mod github;
pub mod log;
pub mod notice;
pub mod platform;
pub mod poll;
mod process;
pub mod rules;
pub mod status;
pub mod store;
pub mod tools;
pub mod verdict;
pub mod watcher;
pub mod wire;
