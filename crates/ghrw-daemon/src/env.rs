//! The daemon's `PATH` when the menu bar app starts it.
//!
//! launchd gives agents a bare `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`), so
//! hooks would not find `gh`, `claude` or `jq`. The app's bundled agent sets
//! `GHRW_LOGIN_PATH=1`, and the daemon then asks the user's login shell for
//! its `PATH`. When the binary runs from inside an `.app`, the bundle's own
//! `Contents/MacOS` (for `gh-review-watcher record-action`) and
//! `Contents/Resources/scripts` (`auto-review`, `submit-review`, ...) go in
//! front, so the example config works without linking scripts by hand.
//! A binary in `<prefix>/bin` gets the same from
//! `<prefix>/share/gh-review-watcher/scripts` when that exists, and
//! `<prefix>/share/gh-review-watcher/bin` (tools a package brings along) at the
//! end.

use ghrw_core::config::{self, Config};
use ghrw_core::log::log;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MARK: &str = "__GHRW_PATH__";

/// `Contents/MacOS` and `Contents/Resources/scripts` when `exe` is
/// `<something>.app/Contents/MacOS/<binary>`.
pub fn bundle_dirs(exe: &Path) -> Option<Vec<PathBuf>> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app";
    is_bundle.then(|| {
        vec![
            macos.to_path_buf(),
            contents.join("Resources").join("scripts"),
        ]
    })
}

/// `<prefix>/share/gh-review-watcher/<name>` for `exe` in `<prefix>/bin`.
fn installed_dir(exe: &Path, name: &str) -> Option<PathBuf> {
    let bin = exe.parent()?;
    if bin.file_name()? != "bin" {
        return None;
    }
    let dir = bin
        .parent()?
        .join("share")
        .join("gh-review-watcher")
        .join(name);
    dir.is_dir().then_some(dir)
}

/// Directories that come with this binary and go in front of `PATH`.
fn own_front_dirs() -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    bundle_dirs(&exe)
        .or_else(|| installed_dir(&exe, "scripts").map(|d| vec![d]))
        .unwrap_or_default()
}

/// The user's config. Without one, the starter config when the scripts its
/// buttons call came with this binary; otherwise an empty one.
pub fn load_config() -> Config {
    if !config::has_config() && !own_front_dirs().is_empty() {
        log("No config.toml: using the starter config");
        Config::starter()
    } else {
        config::load_config()
    }
}

/// `front` then `rest`, without repeating a directory.
pub fn join_path(front: &[PathBuf], rest: &str) -> String {
    let mut seen = Vec::new();
    for dir in front
        .iter()
        .map(|p| p.display().to_string())
        .chain(rest.split(':').map(str::to_string))
    {
        if !dir.is_empty() && !seen.contains(&dir) {
            seen.push(dir);
        }
    }
    seen.join(":")
}

/// The `PATH` printed between markers, ignoring whatever else the shell's
/// startup files print.
pub fn parse_marked(output: &str) -> Option<String> {
    output.lines().find_map(|l| {
        let rest = l.strip_prefix(MARK)?;
        let path = rest.strip_suffix(MARK)?;
        (!path.is_empty()).then(|| path.to_string())
    })
}

fn default_shell() -> &'static str {
    if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/bash"
    }
}

/// Ask the login shell (interactive, so `.zshrc` and tools like mise run)
/// for its `PATH`. Gives up after 10 seconds.
fn login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_shell().to_string());
    // fish keeps PATH as a list; "$PATH" would join it with spaces.
    let path = if shell.ends_with("fish") {
        "(string join : $PATH)"
    } else {
        "\"$PATH\""
    };
    let mut child = Command::new(&shell)
        .args([
            "-l",
            "-i",
            "-c",
            &format!("printf '\\n{MARK}%s{MARK}\\n' {path}"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                log(&format!("PATH: {shell} -l -i did not finish in 10s"));
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    parse_marked(&out)
}

/// Where this binary is.
fn own_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// `path` with `dir` as the last resort.
fn with_last(path: &str, dir: &Path) -> String {
    join_path(&[], &format!("{path}:{}", dir.display()))
}

/// `path` with the scripts that come with this binary in front, and at the
/// end the places `PATH` may lack: this binary's own directory (commands call
/// `gh-review-watcher open`, `copy`, `record-action`), on Linux
/// `~/.local/bin`, where tools go when the system is read-only, and the tools
/// that came with a package.
fn with_own_dirs(path: &str) -> String {
    let mut path = join_path(&own_front_dirs(), path);
    if let Some(dir) = own_dir() {
        path = with_last(&path, &dir);
    }
    if cfg!(target_os = "linux") {
        if let Some(home) = std::env::var_os("HOME") {
            path = with_last(&path, &Path::new(&home).join(".local").join("bin"));
        }
    }
    let exe = std::env::current_exe().ok();
    if let Some(tools) = exe.and_then(|e| installed_dir(&e, "bin")) {
        path = with_last(&path, &tools);
    }
    path
}

/// The part of [`prepare_path`] for a program started from a terminal, whose
/// `PATH` is already the user's. Call before anything else starts threads.
pub fn add_own_dirs() {
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", with_own_dirs(&path));
}

/// Set `PATH` for the daemon and the hooks it runs (see the module docs).
/// Call before anything else starts threads.
pub fn prepare_path() {
    let mut path = std::env::var("PATH").unwrap_or_default();
    if std::env::var("GHRW_LOGIN_PATH").as_deref() == Ok("1") {
        match login_shell_path() {
            Some(p) => path = join_path(&[], &format!("{p}:{path}")),
            None => log("PATH: could not read the login shell's PATH; keeping the current one"),
        }
    }
    path = with_own_dirs(&path);
    log(&format!("PATH for hooks: {path}"));
    std::env::set_var("PATH", path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_bundle_dirs() {
        let exe =
            Path::new("/Applications/GhReviewWatcherBar.app/Contents/MacOS/gh-review-watcher");
        assert_eq!(
            bundle_dirs(exe).unwrap(),
            vec![
                PathBuf::from("/Applications/GhReviewWatcherBar.app/Contents/MacOS"),
                PathBuf::from("/Applications/GhReviewWatcherBar.app/Contents/Resources/scripts"),
            ]
        );
        assert_eq!(
            bundle_dirs(Path::new("/usr/local/bin/gh-review-watcher")),
            None
        );
        assert_eq!(
            bundle_dirs(Path::new("/x/Contents/MacOS/gh-review-watcher")),
            None
        );
    }

    #[test]
    fn finds_scripts_installed_next_to_bin() {
        let prefix = std::env::temp_dir().join(format!("ghrw-prefix-{}", std::process::id()));
        let exe = prefix.join("bin").join("gh-review-watcher");
        assert_eq!(installed_dir(&exe, "scripts"), None);
        let scripts = prefix.join("share/gh-review-watcher/scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        assert_eq!(installed_dir(&exe, "scripts"), Some(scripts));
        assert_eq!(installed_dir(&exe, "bin"), None);
        assert_eq!(
            installed_dir(&prefix.join("gh-review-watcher"), "scripts"),
            None
        );
        std::fs::remove_dir_all(&prefix).unwrap();
    }

    #[test]
    fn joins_without_repeats() {
        let front = [PathBuf::from("/a"), PathBuf::from("/b")];
        assert_eq!(
            join_path(&front, "/b:/usr/bin::/a:/bin"),
            "/a:/b:/usr/bin:/bin"
        );
        assert_eq!(join_path(&[], ""), "");
        let dir = Path::new("/opt/ghrw");
        assert_eq!(with_last("/usr/bin:/bin", dir), "/usr/bin:/bin:/opt/ghrw");
        assert_eq!(with_last("/opt/ghrw:/bin", dir), "/opt/ghrw:/bin");
    }

    #[test]
    fn reads_the_marked_path_among_noise() {
        let out = "welcome!\n\n__GHRW_PATH__/opt/homebrew/bin:/usr/bin__GHRW_PATH__\nbye\n";
        assert_eq!(
            parse_marked(out).as_deref(),
            Some("/opt/homebrew/bin:/usr/bin")
        );
        assert_eq!(parse_marked("no marker"), None);
        assert_eq!(parse_marked("__GHRW_PATH____GHRW_PATH__"), None);
    }
}
