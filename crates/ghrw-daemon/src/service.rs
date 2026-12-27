//! `gh-review-watcher service ...`: run the daemon as a systemd user service.
//!
//! Everything lives under the home directory, so it needs no root and stays
//! when an image-based OS such as SteamOS replaces its system partition. On
//! macOS the menu bar app (or a launchd agent) does this job instead.

use crate::socket_path;
use ghrw_core::log::log_path;
use ghrw_core::tools::in_path;
use ghrw_proto::{self as proto, Pr, ServerMsg};
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const UNIT: &str = "gh-review-watcher.service";

pub const USAGE: &str = "usage: gh-review-watcher service <command>   (Linux with systemd)
  install      start the daemon now and at every login (run again after an update)
  uninstall    stop it and remove the service
  start | stop | restart
  status       is it running, and when did it last poll
  print        print the unit file without installing it

stop, restart, install and uninstall refuse while the daemon runs an action
(a summary being made, for one); --force stops that too.";

/// `~/.config/systemd/user/gh-review-watcher.service`
fn unit_path() -> Result<PathBuf, String> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or("HOME がありません")?;
    Ok(config.join("systemd").join("user").join(UNIT))
}

/// The unit file. systemd expands `%` and `$` in `ExecStart`.
pub fn unit(exe: &Path) -> String {
    let exe = exe
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!(
        r#"# Written by `gh-review-watcher service install`, which overwrites it.
[Unit]
Description=gh-review-watcher daemon (watches GitHub pull requests)
Documentation=https://github.com/EdV4H/gh-review-watcher

[Service]
Type=exec
ExecStart="{exe}" daemon
# Read PATH from the login shell, so hooks find gh, claude and jq.
Environment=GHRW_LOGIN_PATH=1
# Give hooks the display of the desktop that runs when they start.
Environment=GHRW_SESSION_ENV=1
Restart=on-failure
RestartSec=10

[Install]
WantedBy=default.target
"#
    )
}

/// The path to write into the unit: where `PATH` finds this binary, if it is
/// the same file. `exe` itself has symlinks resolved, and would point at an
/// old version after an update (Nix profiles work that way).
fn stable_exe(exe: &Path, path: &str) -> PathBuf {
    let Some(name) = exe.file_name() else {
        return exe.to_path_buf();
    };
    let real = exe.canonicalize().ok();
    path.split(':')
        .filter(|d| d.starts_with('/'))
        .map(|d| Path::new(d).join(name))
        .find(|p| real.is_some() && p.canonicalize().ok() == real)
        .unwrap_or_else(|| exe.to_path_buf())
}

fn systemctl(args: &[&str]) -> Result<(), String> {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("systemctl を起動できませんでした: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!(
        "systemctl --user {} に失敗しました: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

/// One word such as `active` or `enabled`; systemctl exits non-zero for the
/// others, so the status is not an error.
fn systemctl_word(verb: &str) -> String {
    Command::new("systemctl")
        .args(["--user", verb, UNIT])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Whether the service is there and running, for clients that offer controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No systemd user session here.
    Unavailable,
    NotInstalled,
    Stopped,
    Running,
}

/// Asks systemctl, so this takes a moment.
pub fn state() -> State {
    state_of(&systemctl_word("is-active"), || {
        systemctl_word("is-enabled")
    })
}

fn state_of(active: &str, enabled: impl Fn() -> String) -> State {
    match active {
        "active" | "activating" | "reloading" => State::Running,
        "unknown" => State::Unavailable,
        _ => match enabled().as_str() {
            "not-found" | "unknown" => State::NotInstalled,
            _ => State::Stopped,
        },
    }
}

/// What a daemon on the socket says about itself.
#[derive(Debug, Default, PartialEq)]
struct Answer {
    pid: u32,
    /// RFC 3339; empty before the first poll.
    polled_at: String,
    /// `repo#number action` for every action running now.
    running: Vec<String>,
}

/// Ask the daemon at `path`; `None` when nothing listens there.
fn ask_daemon(path: &Path) -> Option<Answer> {
    let stream = UnixStream::connect(path).ok()?;
    // The hello and the latest snapshot come at once.
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let mut answer = Answer::default();
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        match proto::decode::<ServerMsg>(&line) {
            Ok(ServerMsg::Hello { pid, .. }) => answer.pid = pid,
            Ok(ServerMsg::Snapshot { prs, polled_at, .. }) => {
                answer.polled_at = polled_at;
                answer.running = running_actions(&prs);
                break;
            }
            _ => {}
        }
    }
    Some(answer)
}

fn running_actions(prs: &[Pr]) -> Vec<String> {
    prs.iter()
        .flat_map(|pr| {
            pr.running.iter().map(move |name| {
                let name = if name == proto::SUBMIT_REVIEW {
                    "レビューの送信"
                } else {
                    name
                };
                format!("{}#{} {name}", pr.repo, pr.number)
            })
        })
        .collect()
}

/// Stopping the service also stops what it runs, so ask first.
fn check_idle(force: bool) -> Result<(), String> {
    if force {
        return Ok(());
    }
    let running = ask_daemon(&socket_path()).map_or(Vec::new(), |a| a.running);
    if running.is_empty() {
        return Ok(());
    }
    Err(format!(
        "実行中の操作があります。止めると一緒に止まります:\n  {}\n終わってからやり直すか、--force を付けてください",
        running.join("\n  ")
    ))
}

fn is_active() -> bool {
    matches!(
        systemctl_word("is-active").as_str(),
        "active" | "activating" | "reloading"
    )
}

/// A daemon someone started by hand holds the socket; the service could only
/// fail against it.
fn check_no_other_daemon() -> Result<(), String> {
    if is_active() {
        return Ok(());
    }
    match ask_daemon(&socket_path()) {
        Some(a) => Err(format!(
            "ほかの daemon が動いています（pid {}）。止めてからやり直してください",
            a.pid
        )),
        None => Ok(()),
    }
}

/// Wait until the daemon answers. It reads the login shell's PATH first,
/// which may take up to 10 seconds.
fn wait_until_up() -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if ask_daemon(&socket_path()).is_some() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(format!(
        "daemon が起動しませんでした。`journalctl --user -u {UNIT}` と {} を見てください",
        log_path().display()
    ))
}

fn install(force: bool) -> Result<(), String> {
    check_no_other_daemon()?;
    check_idle(force)?;
    let path = unit_path()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = stable_exe(&exe, &std::env::var("PATH").unwrap_or_default());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, unit(&exe)).map_err(|e| format!("{}: {e}", path.display()))?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", UNIT])?;
    // Not `enable --now`: a running older version has to be replaced.
    systemctl(&["restart", UNIT])?;
    wait_until_up()?;
    println!("daemon を登録して起動しました。次のログインからも自動で動きます");
    println!("  {}", path.display());
    Ok(())
}

fn uninstall(force: bool) -> Result<(), String> {
    let path = unit_path()?;
    if !path.exists() {
        println!("登録されていません");
        return Ok(());
    }
    if is_active() {
        check_idle(force)?;
    }
    systemctl(&["disable", "--now", UNIT])?;
    std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    systemctl(&["daemon-reload"])?;
    println!("daemon を止めて、登録を外しました（設定と記録は残しています）");
    Ok(())
}

fn status() {
    println!("登録: {}", systemctl_word("is-enabled"));
    println!("状態: {}", systemctl_word("is-active"));
    match ask_daemon(&socket_path()) {
        Some(a) => {
            println!("応答: あり（pid {}）", a.pid);
            let polled = chrono::DateTime::parse_from_rfc3339(&a.polled_at)
                .map(|t| t.with_timezone(&chrono::Local).format("%F %T").to_string())
                .unwrap_or_else(|_| "まだ".to_string());
            println!("最後の取得: {polled}");
            for r in a.running {
                println!("実行中: {r}");
            }
        }
        None => println!("応答: なし"),
    }
    println!("ログ: {}", log_path().display());
}

/// `gh-review-watcher service <args>`
pub fn run(args: &[String]) -> Result<(), String> {
    let mut words: Vec<&str> = args.iter().map(String::as_str).collect();
    let before = words.len();
    words.retain(|w| *w != "--force");
    let force = words.len() != before;

    match words.as_slice() {
        ["-h" | "--help"] => {
            println!("{USAGE}");
            return Ok(());
        }
        ["print"] => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let path = std::env::var("PATH").unwrap_or_default();
            print!("{}", unit(&stable_exe(&exe, &path)));
            return Ok(());
        }
        ["install" | "uninstall" | "start" | "stop" | "restart" | "status"] => {}
        _ => return Err(USAGE.to_string()),
    }
    if !in_path("systemctl", &std::env::var("PATH").unwrap_or_default()) {
        return Err(if cfg!(target_os = "macos") {
            "macOS では、メニューバーアプリか `gh-review-watcher daemon --print-launchd-plist` を使ってください"
        } else {
            "systemd（systemctl）が見つかりません。`gh-review-watcher daemon` を自動で起動するように設定してください"
        }
        .to_string());
    }
    match words[0] {
        "install" => install(force),
        "uninstall" => uninstall(force),
        "start" => {
            check_no_other_daemon()?;
            systemctl(&["start", UNIT])?;
            wait_until_up()
        }
        "stop" => {
            check_idle(force)?;
            systemctl(&["stop", UNIT])
        }
        "restart" => {
            check_no_other_daemon()?;
            check_idle(force)?;
            systemctl(&["restart", UNIT])?;
            wait_until_up()
        }
        _ => {
            status();
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_reads_both_answers() {
        let state = |active, enabled: &str| state_of(active, || enabled.to_string());
        assert_eq!(state("active", "enabled"), State::Running);
        assert_eq!(state("inactive", "enabled"), State::Stopped);
        assert_eq!(state("failed", "disabled"), State::Stopped);
        // systemctl calls a unit it does not know inactive.
        assert_eq!(state("inactive", "not-found"), State::NotInstalled);
        assert_eq!(state("inactive", "unknown"), State::NotInstalled);
        // No systemctl, or no user session.
        assert_eq!(state("unknown", "unknown"), State::Unavailable);
    }

    #[test]
    fn unit_runs_the_daemon_with_the_users_path() {
        let u = unit(Path::new("/home/deck/.local/bin/gh-review-watcher"));
        assert!(u.contains("ExecStart=\"/home/deck/.local/bin/gh-review-watcher\" daemon\n"));
        assert!(u.contains("Environment=GHRW_LOGIN_PATH=1\n"));
        assert!(u.contains("Environment=GHRW_SESSION_ENV=1\n"));
        assert!(u.contains("WantedBy=default.target\n"));
    }

    #[test]
    fn unit_escapes_what_systemd_expands() {
        let u = unit(Path::new("/a b/100%/$x/\"q\"/ghrw"));
        assert!(
            u.contains(r#"ExecStart="/a b/100%%/$$x/\"q\"/ghrw" daemon"#),
            "{u}"
        );
    }

    #[test]
    fn prefers_the_link_on_path_over_the_resolved_file() {
        let dir = std::env::temp_dir().join(format!("ghrw-exe-{}", std::process::id()));
        let (store, profile) = (dir.join("store-v1"), dir.join("profile"));
        std::fs::create_dir_all(&store).unwrap();
        std::fs::create_dir_all(&profile).unwrap();
        let exe = store.join("ghrw");
        std::fs::write(&exe, "").unwrap();
        let link = profile.join("ghrw");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&exe, &link).unwrap();

        let path = format!("relative:/nonexistent:{}", profile.display());
        assert_eq!(stable_exe(&exe, &path), link);
        assert_eq!(stable_exe(&exe, "/usr/bin"), exe);
        // Another program of the same name does not count.
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "").unwrap();
        assert_eq!(stable_exe(&exe, &path), exe);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn asks_a_daemon_what_it_is_doing() {
        use std::io::Write;
        let sock = std::env::temp_dir().join(format!("ghrw-ask-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        assert_eq!(ask_daemon(&sock), None);

        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let pr = Pr {
                repo: "o/r".into(),
                number: 7,
                running: vec!["まとめを作る".into(), proto::SUBMIT_REVIEW.into()],
                ..Pr::default()
            };
            let snapshot = ServerMsg::Snapshot {
                prs: vec![pr, Pr::default()],
                warnings: vec![],
                auto_actions: vec![],
                polled_at: "2026-12-27T00:00:00Z".into(),
                actions: vec![],
                has_on_select: false,
                has_submit_review: false,
                interval: 120,
            };
            let hello = ServerMsg::Hello {
                version: proto::PROTOCOL_VERSION,
                pid: 42,
            };
            s.write_all((proto::encode(&hello) + &proto::encode(&snapshot)).as_bytes())
                .unwrap();
        });
        assert_eq!(
            ask_daemon(&sock),
            Some(Answer {
                pid: 42,
                polled_at: "2026-12-27T00:00:00Z".into(),
                running: vec!["o/r#7 まとめを作る".into(), "o/r#7 レビューの送信".into()],
            })
        );
        server.join().unwrap();
        let _ = std::fs::remove_file(&sock);
    }

    #[test]
    fn unknown_commands_show_the_usage() {
        for args in [&[][..], &["nope"][..], &["install", "extra"][..]] {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            assert_eq!(run(&args).unwrap_err(), USAGE);
        }
    }
}
