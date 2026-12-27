use crate::github::PullRequest;
use crate::log::log;
use crate::poll::HookRun;
use crate::status::Status;
use std::process::{Command, Stdio};

fn shell_escape(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn expand_template(template: &str, pr: &PullRequest) -> String {
    expand_with_prev(template, pr, None)
}

/// Like [`expand_template`], also filling `{prev_status}` (empty when `None`).
pub fn expand_with_prev(template: &str, pr: &PullRequest, prev_status: Option<Status>) -> String {
    template
        .replace("{prev_status}", prev_status.map(|s| s.id()).unwrap_or(""))
        .replace("{repo}", pr.repo())
        .replace("{number}", &pr.number.to_string())
        .replace("{title}", &shell_escape(&pr.title))
        .replace("{author}", pr.author())
        .replace("{url}", &pr.url)
        .replace("{labels}", &shell_escape(&pr.labels_str()))
        .replace("{kind}", pr.kind.id())
        .replace("{status}", pr.status.map(|s| s.id()).unwrap_or(""))
        .replace("{head_sha}", &pr.detail.head_sha)
        .replace("{policy}", pr.policy.map(|p| p.id()).unwrap_or(""))
        .replace(
            "{rule}",
            pr.rule.as_ref().map(|r| r.id.as_str()).unwrap_or(""),
        )
}

pub fn run_command(command: &str, pr: &PullRequest) {
    spawn(expand_template(command, pr));
}

/// Like [`run_command`], then call `done` on a background thread once the
/// command has exited, whether it succeeded or not.
pub fn run_command_then(command: &str, pr: &PullRequest, done: impl FnOnce() + Send + 'static) {
    spawn_then(expand_template(command, pr), Some(Box::new(done)));
}

/// Like [`run_command_then`], writing `input` to the command's stdin.
pub fn run_command_with_input_then(
    command: &str,
    pr: &PullRequest,
    input: String,
    done: impl FnOnce() + Send + 'static,
) {
    spawn_with(
        expand_template(command, pr),
        Some(input),
        Some(Box::new(done)),
    );
}

/// Run a hook the poll planned, with `{prev_status}` filled in.
pub fn run_hook(run: &HookRun) {
    spawn(expand_with_prev(&run.command, &run.pr, run.prev_status));
}

fn spawn(expanded: String) {
    spawn_then(expanded, None);
}

type Done = Box<dyn FnOnce() + Send>;

fn spawn_then(expanded: String, done: Option<Done>) {
    spawn_with(expanded, None, done);
}

fn spawn_with(expanded: String, input: Option<String>, done: Option<Done>) {
    log(&format!("Running: {expanded}"));
    let mut cmd = Command::new("sh");
    crate::platform::use_session_env(&mut cmd);
    match cmd
        .arg("-c")
        .arg(&expanded)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(mut child) => {
            // Wait for the child in a separate thread to capture stderr
            std::thread::spawn(move || {
                if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
                    use std::io::Write;
                    // A command that does not read its input is not an error.
                    let _ = stdin.write_all(input.as_bytes());
                }
                match child.wait_with_output() {
                    Ok(output) => {
                        if !output.status.success() {
                            let stderr = String::from_utf8_lossy(&output.stderr);
                            log(&format!(
                                "Command failed (exit {}): {}",
                                output.status, stderr
                            ));
                        } else {
                            log("Command succeeded");
                        }
                    }
                    Err(e) => {
                        log(&format!("Failed to wait for command: {e}"));
                    }
                }
                if let Some(done) = done {
                    done();
                }
            });
        }
        Err(e) => {
            log(&format!(
                "Failed to spawn command: {e}\nCommand: {expanded}"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_command_then_calls_back_after_the_command_exits() {
        let (tx, rx) = std::sync::mpsc::channel();
        let marker = std::env::temp_dir().join(format!("ghrw-then-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let cmd = format!("sleep 0.2; touch {}", marker.display());
        let m = marker.clone();
        run_command_then(&cmd, &PullRequest::default(), move || {
            tx.send(m.exists()).unwrap();
        });
        let existed = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(existed, "callback ran before the command finished");
        let _ = std::fs::remove_file(&marker);
    }
    #[test]
    fn input_reaches_the_commands_stdin() {
        let (tx, rx) = std::sync::mpsc::channel();
        let out = std::env::temp_dir().join(format!("ghrw-stdin-{}", std::process::id()));
        let cmd = format!("cat > {}", out.display());
        let o = out.clone();
        run_command_with_input_then(
            &cmd,
            &PullRequest::default(),
            "{\"a\":1}".into(),
            move || {
                tx.send(std::fs::read_to_string(&o).unwrap_or_default())
                    .unwrap();
            },
        );
        let got = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(got, "{\"a\":1}");
        let _ = std::fs::remove_file(&out);
    }

    use crate::github::{AuthorInfo, LabelInfo, PrKind, RepoInfo};

    fn sample_pr(title: &str, labels: &[&str]) -> PullRequest {
        PullRequest {
            repository: RepoInfo {
                name_with_owner: "owner/repo".to_string(),
            },
            number: 42,
            title: title.to_string(),
            author: AuthorInfo {
                login: "alice".to_string(),
            },
            updated_at: "2026-12-20T00:00:00Z".to_string(),
            url: "https://github.com/owner/repo/pull/42".to_string(),
            labels: labels
                .iter()
                .map(|l| LabelInfo {
                    name: l.to_string(),
                    color: String::new(),
                })
                .collect(),
            kind: PrKind::Review,
            ..PullRequest::default()
        }
    }

    #[test]
    fn expands_all_placeholders() {
        let pr = sample_pr("Fix bug", &["yolo", "ui"]);
        let out = expand_template("{repo}#{number} {title} by {author} {url} [{labels}]", &pr);
        assert_eq!(
            out,
            "owner/repo#42 'Fix bug' by alice https://github.com/owner/repo/pull/42 ['yolo, ui']"
        );
    }

    #[test]
    fn title_is_shell_quoted_even_with_single_quotes() {
        let pr = sample_pr("it's $(rm -rf ~)", &[]);
        let out = expand_template("echo {title}", &pr);
        assert_eq!(out, "echo 'it'\\''s $(rm -rf ~)'");
    }

    #[test]
    fn expands_kind_status_and_head_sha() {
        let mut pr = sample_pr("t", &[]);
        pr.kind = PrKind::Mine;
        pr.status = Some(crate::status::Status::CiFailed);
        pr.detail.head_sha = "abc123".to_string();
        assert_eq!(
            expand_template("{kind} {status} {head_sha}", &pr),
            "mine ci_failed abc123"
        );
        pr.status = None;
        assert_eq!(expand_template("[{status}]", &pr), "[]");
    }

    #[test]
    fn expands_prev_status() {
        let mut pr = sample_pr("t", &[]);
        pr.status = Some(Status::CiFailed);
        assert_eq!(
            expand_with_prev("{prev_status}->{status}", &pr, Some(Status::WaitingReview)),
            "waiting_review->ci_failed"
        );
        assert_eq!(expand_template("[{prev_status}]", &pr), "[]");
    }
}
