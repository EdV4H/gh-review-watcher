//! Starting and stopping the daemon, by calling `gh-review-watcher service`.

use crate::health::{Command, Service};
use ghrw_daemon::service;
use std::path::PathBuf;

/// What systemd says about the service.
pub async fn query() -> Service {
    tokio::task::spawn_blocking(|| match service::state() {
        service::State::Unavailable => Service::Unavailable,
        service::State::NotInstalled => Service::NotInstalled,
        service::State::Stopped => Service::Stopped,
        service::State::Running => Service::Running,
    })
    .await
    .unwrap_or_default()
}

/// The command line program next to this one, else the one on PATH.
fn cli() -> PathBuf {
    const NAME: &str = "gh-review-watcher";
    std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name(NAME))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| NAME.into())
}

fn args(command: Command, service: Service, force: bool) -> Vec<&'static str> {
    let verb = match command {
        // Also makes it start at login, like the macOS app does.
        Command::Start if service == Service::NotInstalled => "install",
        Command::Start => "start",
        Command::Restart => "restart",
        Command::Stop => "stop",
    };
    let mut args = vec!["service", verb];
    if force {
        args.push("--force");
    }
    args
}

/// Runs it to the end; the error is what it printed.
pub async fn run(command: Command, service: Service, force: bool) -> Result<(), String> {
    let cli = cli();
    let out = tokio::process::Command::new(&cli)
        .args(args(command, service, force))
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("{} を起動できませんでした: {e}", cli.display()))?;
    if out.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starting_registers_the_service_when_it_is_missing() {
        assert_eq!(
            args(Command::Start, Service::NotInstalled, false),
            ["service", "install"]
        );
        assert_eq!(
            args(Command::Start, Service::Stopped, false),
            ["service", "start"]
        );
        assert_eq!(
            args(Command::Restart, Service::Running, true),
            ["service", "restart", "--force"]
        );
    }
}
