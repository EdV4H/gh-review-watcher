//! What differs between macOS and Linux: opening a URL, copying text, and how
//! to install a missing tool. `gh-review-watcher open` / `copy` expose the
//! first two, so one config.toml works on both.

use crate::process::output_within;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

/// What the session offers, read from the environment.
#[derive(Debug, Clone, Copy, Default)]
struct Session {
    macos: bool,
    wayland: bool,
    x11: bool,
}

impl Session {
    fn current() -> Self {
        let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        Session {
            macos: cfg!(target_os = "macos"),
            wayland: set("WAYLAND_DISPLAY"),
            x11: set("DISPLAY"),
        }
    }
}

/// One command to try. With `stdin`, the text goes to its standard input.
#[derive(Debug, PartialEq)]
struct Attempt {
    argv: Vec<String>,
    stdin: bool,
}

fn attempt(argv: &[&str], stdin: bool) -> Attempt {
    Attempt {
        argv: argv.iter().map(|s| s.to_string()).collect(),
        stdin,
    }
}

/// Commands that open `url`, best first.
fn open_attempts(s: Session, url: &str) -> Vec<Attempt> {
    if s.macos {
        return vec![attempt(&["open", url], false)];
    }
    let xdg = attempt(&["xdg-open", url], false);
    // The desktop portal needs only the session bus. A daemon that systemd
    // started before the desktop has no display variables, and without them
    // xdg-open looks for a terminal browser instead.
    let portal = attempt(
        &[
            "busctl",
            "--user",
            "--",
            "call",
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.OpenURI",
            "OpenURI",
            "ssa{sv}",
            "",
            url,
            "0",
        ],
        false,
    );
    if s.wayland || s.x11 {
        vec![xdg, portal]
    } else {
        vec![portal]
    }
}

/// Commands that put `text` on the clipboard, best first.
fn copy_attempts(s: Session, text: &str) -> Vec<Attempt> {
    if s.macos {
        return vec![attempt(&["pbcopy"], true)];
    }
    let mut out = Vec::new();
    if s.wayland {
        out.push(attempt(&["wl-copy"], true));
    }
    if s.x11 {
        out.push(attempt(&["xclip", "-selection", "clipboard"], true));
        out.push(attempt(&["xsel", "--clipboard", "--input"], true));
    }
    // KDE's clipboard manager, reachable without any extra package.
    out.push(attempt(
        &[
            "busctl",
            "--user",
            "--",
            "call",
            "org.kde.klipper",
            "/klipper",
            "org.kde.klipper.klipper",
            "setClipboardContents",
            "s",
            text,
        ],
        false,
    ));
    out
}

fn run(a: &Attempt, text: &str) -> Result<(), String> {
    let name = &a.argv[0];
    let mut child = Command::new(name)
        .args(&a.argv[1..])
        .stdin(if a.stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        // Clipboard tools stay in the background to serve the text, so
        // nothing may wait for their output to close.
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // The exit status tells whether it worked.
        let _ = stdin.write_all(text.as_bytes());
    }
    let status = child.wait().map_err(|e| format!("{name}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name}: {status}"))
    }
}

/// Run the attempts in order until one works.
fn first_working(attempts: &[Attempt], text: &str) -> Result<(), String> {
    let mut errors = Vec::new();
    for a in attempts {
        match run(a, text) {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(e),
        }
    }
    Err(errors.join(" / "))
}

/// Open a web page in the default browser.
pub fn open_url(url: &str) -> Result<(), String> {
    // Never a file, or an option of the command that opens it.
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(format!("not a web URL: {url}"));
    }
    first_working(&open_attempts(Session::current(), url), "")
        .map_err(|e| format!("ブラウザを開けませんでした（{e}）"))
}

/// Put `text` on the clipboard.
pub fn copy_text(text: &str) -> Result<(), String> {
    first_working(&copy_attempts(Session::current(), text), text)
        .map_err(|e| format!("コピーできませんでした（{e}）"))
}

/// What a program needs to reach the desktop and to know which one it is.
const SESSION_VARS: [&str; 8] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "DESKTOP_SESSION",
    "KDE_FULL_SESSION",
    "KDE_SESSION_VERSION",
];

/// [`SESSION_VARS`] in the output of `systemctl --user show-environment`;
/// `None` for the ones it lacks.
fn parse_session_env(output: &str) -> Vec<(&'static str, Option<String>)> {
    SESSION_VARS
        .iter()
        .map(|name| {
            let value = output
                .lines()
                .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
                // `$'...'` quotes odd characters; none of these has any.
                .filter(|v| !v.is_empty() && !v.starts_with("$'"));
            (*name, value.map(str::to_string))
        })
        .collect()
}

/// Give `cmd` the display of the desktop that runs now. The systemd service
/// starts at login, maybe before the desktop, and outlives switching to
/// another one (SteamOS: Desktop and Game Mode), so its own environment does
/// not tell. The service sets `GHRW_SESSION_ENV=1`; without it, or if systemd
/// does not answer, `cmd` just inherits.
pub fn use_session_env(cmd: &mut Command) {
    if std::env::var("GHRW_SESSION_ENV").as_deref() != Ok("1") {
        return;
    }
    let out = output_within(
        Command::new("systemctl").args(["--user", "show-environment"]),
        Duration::from_secs(2),
    );
    let Ok(out) = out else { return };
    if !out.status.success() {
        return;
    }
    for (name, value) in parse_session_env(&String::from_utf8_lossy(&out.stdout)) {
        match value {
            Some(v) => cmd.env(name, v),
            None => cmd.env_remove(name),
        };
    }
}

/// How to install `tool` (`gh` or `jq`) here.
pub fn install_hint(tool: &str) -> String {
    install_hint_for(cfg!(target_os = "macos"), tool)
}

fn install_hint_for(macos: bool, tool: &str) -> String {
    if macos {
        return format!("brew install {tool}");
    }
    let page = match tool {
        "gh" => "https://github.com/cli/cli/releases",
        "jq" => "https://jqlang.org/download/",
        _ => return format!("{tool} を PATH に置く"),
    };
    format!("パッケージ管理か {page} から。~/.local/bin でもよい")
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://github.com/o/r/pull/1";

    fn session(macos: bool, wayland: bool, x11: bool) -> Session {
        Session {
            macos,
            wayland,
            x11,
        }
    }

    fn names(attempts: &[Attempt]) -> Vec<&str> {
        attempts.iter().map(|a| a.argv[0].as_str()).collect()
    }

    #[test]
    fn opens_with_the_platforms_command() {
        assert_eq!(
            open_attempts(session(true, false, false), URL),
            vec![attempt(&["open", URL], false)]
        );
        assert_eq!(
            names(&open_attempts(session(false, true, false), URL)),
            ["xdg-open", "busctl"]
        );
        // No display (a daemon started before the desktop): the portal only.
        assert_eq!(
            names(&open_attempts(session(false, false, false), URL)),
            ["busctl"]
        );
    }

    #[test]
    fn copies_with_what_the_session_has() {
        assert_eq!(
            names(&copy_attempts(session(true, false, false), "x")),
            ["pbcopy"]
        );
        assert_eq!(
            names(&copy_attempts(session(false, true, true), "x")),
            ["wl-copy", "xclip", "xsel", "busctl"]
        );
        let klipper = copy_attempts(session(false, false, false), "-x y");
        assert_eq!(names(&klipper), ["busctl"]);
        assert_eq!(klipper[0].argv.last().unwrap(), "-x y");
        assert!(!klipper[0].stdin);
    }

    #[test]
    fn opens_web_pages_only() {
        for bad in ["-a Calculator", "/etc/passwd", "file:///etc/passwd", ""] {
            assert!(
                open_url(bad).unwrap_err().contains("not a web URL"),
                "{bad}"
            );
        }
    }

    #[test]
    fn falls_back_until_one_works() {
        let missing = attempt(&["ghrw-no-such-command"], false);
        let fails = attempt(&["sh", "-c", "exit 3"], false);
        let reads = attempt(&["sh", "-c", "test \"$(cat)\" = 'a b'"], true);
        assert_eq!(first_working(&[missing, fails, reads], "a b"), Ok(()));

        let missing = attempt(&["ghrw-no-such-command"], false);
        let fails = attempt(&["sh", "-c", "exit 3"], false);
        let e = first_working(&[missing, fails], "").unwrap_err();
        assert!(e.contains("ghrw-no-such-command") && e.contains('3'), "{e}");
    }

    #[test]
    fn reads_the_desktops_display_from_systemd() {
        let env = parse_session_env(
            "HOME=/home/deck\nDISPLAY=:0\nWAYLAND_DISPLAY=wayland-0\nMY_DISPLAY=:9\n\
             XAUTHORITY=\nXDG_CURRENT_DESKTOP=KDE\nDESKTOP_SESSION=$'a\\nb'\n",
        );
        let get = |n: &str| env.iter().find(|(k, _)| *k == n).unwrap().1.as_deref();
        assert_eq!(get("DISPLAY"), Some(":0"));
        assert_eq!(get("WAYLAND_DISPLAY"), Some("wayland-0"));
        assert_eq!(get("XDG_CURRENT_DESKTOP"), Some("KDE"));
        assert_eq!(get("XAUTHORITY"), None);
        assert_eq!(get("DESKTOP_SESSION"), None);
        assert_eq!(get("KDE_FULL_SESSION"), None);
    }

    #[test]
    fn install_hints_fit_the_platform() {
        assert_eq!(install_hint_for(true, "gh"), "brew install gh");
        assert!(install_hint_for(false, "gh").contains("cli/cli/releases"));
        assert!(!install_hint_for(false, "jq").contains("brew"));
    }
}
