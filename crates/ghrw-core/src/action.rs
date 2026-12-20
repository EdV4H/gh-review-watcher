use crate::github::PullRequest;
use crate::log::log;
use std::process::{Command, Stdio};

fn shell_escape(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn expand_template(template: &str, pr: &PullRequest) -> String {
    template
        .replace("{repo}", pr.repo())
        .replace("{number}", &pr.number.to_string())
        .replace("{title}", &shell_escape(&pr.title))
        .replace("{author}", pr.author())
        .replace("{url}", &pr.url)
        .replace("{labels}", &shell_escape(&pr.labels_str()))
        .replace("{kind}", pr.kind.id())
        .replace("{status}", pr.status.map(|s| s.id()).unwrap_or(""))
        .replace("{head_sha}", &pr.detail.head_sha)
}

pub fn run_command(command: &str, pr: &PullRequest) {
    let expanded = expand_template(command, pr);
    log(&format!("Running: {expanded}"));
    match Command::new("sh")
        .arg("-c")
        .arg(&expanded)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => {
            // Wait for the child in a separate thread to capture stderr
            std::thread::spawn(move || match child.wait_with_output() {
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
}
