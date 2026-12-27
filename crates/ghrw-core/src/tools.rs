//! Checks for the command-line tools the app leans on, with messages a
//! first-time user can act on.

use crate::config::Config;
use crate::platform::install_hint;
use std::path::Path;

/// `name` is an executable file in one of `path`'s directories.
pub fn in_path(name: &str, path: &str) -> bool {
    path.split(':').filter(|d| !d.is_empty()).any(|d| {
        let p = Path::new(d).join(name);
        is_executable(&p)
    })
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// Every command the config can run.
fn commands(cfg: &Config) -> impl Iterator<Item = &str> {
    cfg.on_new_pr
        .iter()
        .chain(&cfg.on_poll)
        .chain(&cfg.on_remove)
        .chain(&cfg.on_status_change)
        .chain(&cfg.actions)
        .map(|a| a.command.as_str())
        .chain(cfg.on_select.iter().map(|s| s.command.as_str()))
        .chain(cfg.submit_review.iter().map(|s| s.command.as_str()))
}

/// Warnings for tools that the configured scripts need but `path` lacks.
/// `gh` itself is reported by the poll (see [`explain_gh_failure`]).
pub fn missing_tool_warnings(cfg: &Config, path: &str) -> Vec<String> {
    let uses = |script: &str| commands(cfg).any(|c| c.contains(script));
    let mut needed: Vec<(&str, String)> = Vec::new();
    if uses("auto-review") {
        needed.push(("claude", "Claude Code（auto-review が使う）".to_string()));
    }
    if uses("auto-review") || uses("submit-review") || uses("auto-merge") {
        needed.push(("jq", format!("jq（{}）", install_hint("jq"))));
    }
    needed
        .into_iter()
        .filter(|(bin, _)| !in_path(bin, path))
        .map(|(bin, what)| {
            format!("{bin} が PATH にありません: {what}。入れたら daemon を起動し直してください")
        })
        .collect()
}

/// A message for a failed `gh` call that says what to do. `spawn_failed`
/// is the error from starting the process or from giving up on it.
pub fn explain_gh_failure(spawn_failed: Option<&std::io::Error>, stderr: &str) -> String {
    if let Some(e) = spawn_failed {
        if e.kind() == std::io::ErrorKind::TimedOut {
            return format!("gh から返事がありませんでした。次の取得でやり直します（{e}）");
        }
        return if e.kind() == std::io::ErrorKind::NotFound {
            format!(
                "gh（GitHub CLI）が見つかりません。入れて（{}）、gh auth login でログインしてください",
                install_hint("gh")
            )
        } else {
            format!("gh を起動できませんでした: {e}")
        };
    }
    let s = stderr.trim();
    let lower = s.to_lowercase();
    if lower.contains("gh auth login")
        || lower.contains("not logged in")
        || lower.contains("http 401")
        || lower.contains("bad credentials")
    {
        return format!(
            "gh がログインしていません。端末で gh auth login を実行してください（{s}）"
        );
    }
    format!("gh command failed: {s}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hung_gh_is_reported_as_such() {
        let e = std::io::Error::new(std::io::ErrorKind::TimedOut, "no answer within 60 seconds");
        assert!(explain_gh_failure(Some(&e), "").contains("返事がありません"));
    }

    #[test]
    fn finds_executables_only() {
        let dir = std::env::temp_dir().join(format!("ghrw-tools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("tool-x");
        let plain = dir.join("tool-y");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::write(&plain, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!("/nonexistent::{}", dir.display());
        assert!(in_path("tool-x", &path));
        assert!(!in_path("tool-y", &path));
        assert!(!in_path("tool-z", &path));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn warns_only_for_tools_the_config_uses() {
        let cfg: Config = toml::from_str(
            r#"
            [[actions]]
            name = "a"
            command = "auto-review '{repo}' '{number}' report"
            "#,
        )
        .unwrap();
        let w = missing_tool_warnings(&cfg, "/nonexistent");
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].starts_with("claude"));
        assert!(w[1].starts_with("jq"));

        let cfg: Config = toml::from_str(
            r#"
            [[actions]]
            name = "m"
            command = "auto-merge '{repo}' '{number}' on"
            "#,
        )
        .unwrap();
        let w = missing_tool_warnings(&cfg, "/nonexistent");
        assert_eq!(w.len(), 1);
        assert!(w[0].starts_with("jq"));

        let plain: Config = toml::from_str("").unwrap();
        assert!(missing_tool_warnings(&plain, "/nonexistent").is_empty());
    }

    #[test]
    fn explains_gh_failures() {
        let nf = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert!(explain_gh_failure(Some(&nf), "").contains(&install_hint("gh")));
        let msg = explain_gh_failure(
            None,
            "To get started with GitHub CLI, please run:  gh auth login\n",
        );
        assert!(msg.starts_with("gh がログインしていません"));
        assert!(explain_gh_failure(None, "HTTP 401: Bad credentials").contains("gh auth login"));
        assert_eq!(
            explain_gh_failure(None, "HTTP 502\n"),
            "gh command failed: HTTP 502"
        );
    }
}
