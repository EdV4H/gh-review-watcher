//! Wire format between the daemon and its clients.
//!
//! The daemon listens on a Unix socket. Each message is one JSON object on
//! one line, tagged by `"type"`. On connect the daemon sends [`ServerMsg::Hello`]
//! and the latest [`ServerMsg::Snapshot`]; after every poll it sends a new
//! snapshot and, when something happened, [`ServerMsg::Event`]s.
//!
//! Enum-like values (kind, status, policy) are their string ids, so clients in
//! any language can switch on them; labels for display come alongside.
//!
//! ```text
//! <- {"type":"hello","version":1,"pid":123}
//! <- {"type":"snapshot","prs":[...],"warnings":[],"auto_actions":[],"polled_at":"..."}
//! -> {"type":"refresh"}
//! <- {"type":"ack","ok":true,"message":"refreshing"}
//! ```

use serde::{Deserialize, Serialize};

/// Bumped on incompatible changes. Clients should refuse other versions.
pub const PROTOCOL_VERSION: u32 = 1;

/// One PR as clients see it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Pr {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
    pub updated_at: String,
    pub labels: Vec<String>,
    /// `review`, `mine` or `assigned`.
    pub kind: String,
    /// Status id (`new`, `decide`, `ci_failed`, ...); `None` for assigned-only.
    pub status: Option<String>,
    /// Japanese label of `status`.
    pub status_label: Option<String>,
    /// The ball is in the viewer's court.
    pub needs_me: bool,
    pub review_requested: bool,
    pub assigned: bool,
    pub head_sha: String,
    /// Policy id from rules.toml; review side only.
    pub policy: Option<String>,
    pub policy_label: Option<String>,
    pub rule: Option<RuleRef>,
    pub verdict: Option<Verdict>,
    /// Names of the `[[actions]]` whose `when` matches this PR, for buttons
    /// next to it (the snapshot's `actions` lists them all).
    #[serde(default)]
    pub actions: Vec<String>,
    /// The one of `actions` that the verdict's `recommend` points at (an
    /// action lists what it stands for in `recommend`).
    #[serde(default)]
    pub recommended_action: Option<String>,
    /// The one of `actions` that makes the PR's summary.
    #[serde(default)]
    pub summary_action: Option<String>,
    /// Merge method (`MERGE`, `SQUASH` or `REBASE`) when GitHub's auto-merge
    /// is on for this PR.
    #[serde(default)]
    pub auto_merge: Option<String>,
    /// Names of the `[[actions]]` (or [`SUBMIT_REVIEW`]) the daemon is
    /// running on this PR right now, for a loading state.
    #[serde(default)]
    pub running: Vec<String>,
    /// The description and the size of the change, to read when there is no
    /// summary. `None` until the daemon fetched the PR.
    #[serde(default)]
    pub about: Option<About>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct About {
    /// The PR's description, as Markdown. Very long ones are cut.
    pub body: String,
    /// Branch names.
    pub base: String,
    pub head: String,
    pub additions: u32,
    pub deletions: u32,
    pub changed_files: u32,
    /// Paths of the first 100 changed files.
    pub files: Vec<String>,
}

/// The name [`Pr::running`] uses while `[submit_review]` runs.
pub const SUBMIT_REVIEW: &str = "[submit_review]";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleRef {
    pub id: String,
    pub guard: bool,
    /// Past its `review_by`.
    pub expired: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// `reviewing`, `done` or `skipped`.
    pub state: String,
    pub reviewed_sha: String,
    pub must: u32,
    pub want: u32,
    pub nit: u32,
    pub recommend: Option<String>,
    pub report: Option<String>,
    /// Overview of the review, one or two sentences.
    #[serde(default)]
    pub summary: Option<String>,
    /// must, then want, then nit.
    #[serde(default)]
    pub findings: Vec<Finding>,
}

/// One review finding; lines are in the PR's head at `reviewed_sha`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// `must`, `want` or `nit`.
    pub severity: String,
    pub title: String,
    pub path: String,
    pub line_start: u32,
    pub line_end: Option<u32>,
    pub problem: String,
    pub impact: String,
    pub suggestion: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AutoAction {
    pub at: String,
    pub repo: String,
    pub number: u64,
    pub action: String,
    pub policy: String,
    pub rule: String,
    pub sha: String,
    pub note: String,
}

/// Something that happened in one poll, for notifications.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// A new review request (or assignment).
    NewPr { pr: Pr },
    /// A PR left the requested/assigned set (merged, closed, reviewed...).
    Removed { pr: Pr },
    StatusChanged {
        pr: Pr,
        from: Option<String>,
        to: Option<String>,
    },
    /// Automation did something on its own.
    AutoAction { action: AutoAction },
}

/// What a rule added from a client matches on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "field", content = "value", rename_all = "snake_case")]
pub enum RuleTarget {
    Author(String),
    Repo(String),
    Label(String),
}

/// Daemon → client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Hello {
        version: u32,
        pid: u32,
    },
    Snapshot {
        prs: Vec<Pr>,
        warnings: Vec<String>,
        auto_actions: Vec<AutoAction>,
        /// RFC 3339 time of the poll.
        polled_at: String,
        /// Names of the configured `[[actions]]`, for a client's menu.
        actions: Vec<String>,
        /// `[on_select]` is configured, so [`ClientMsg::Select`] does
        /// something. Clients without it open the PR themselves.
        #[serde(default)]
        has_on_select: bool,
        /// `[submit_review]` is configured, so [`ClientMsg::SubmitReview`]
        /// does something (inline comments from a summary).
        #[serde(default)]
        has_submit_review: bool,
        /// Seconds between polls, so a client can tell when they stopped.
        #[serde(default)]
        interval: u64,
    },
    Event {
        // Boxed only to keep `ServerMsg` small; the JSON is the same.
        event: Box<Event>,
    },
    /// The last poll failed; the previous snapshot still stands.
    PollError {
        message: String,
    },
    /// Reply to a client request.
    Ack {
        ok: bool,
        message: String,
    },
}

/// Client → daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// Poll now.
    Refresh,
    /// Run one of the configured `[[actions]]` (by name) on a PR.
    RunAction {
        repo: String,
        number: u64,
        action: String,
    },
    /// Run `[on_select]` on a PR (the TUI's Enter).
    Select { repo: String, number: u64 },
    /// Append a rule to rules.toml. `policy` is a policy id.
    AddRule {
        target: RuleTarget,
        policy: String,
        /// `YYYY-MM-DD`; omitted means no review date.
        review_by: Option<String>,
    },
    /// Send one review with inline comments through `[submit_review]`.
    SubmitReview {
        repo: String,
        number: u64,
        review: ReviewDraft,
    },
}

/// A review the viewer put together from a summary's findings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewDraft {
    /// The commit the comments' lines are in (the verdict's `reviewed_sha`).
    pub sha: String,
    /// `COMMENT`, `REQUEST_CHANGES` or `APPROVE`.
    pub event: String,
    pub body: String,
    pub comments: Vec<InlineComment>,
}

/// One inline comment; lines are in the head at the draft's `sha`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InlineComment {
    pub path: String,
    pub line_start: u32,
    pub line_end: Option<u32>,
    pub body: String,
}

/// Review events a [`ReviewDraft`] can carry.
pub const REVIEW_EVENTS: [&str; 3] = ["COMMENT", "REQUEST_CHANGES", "APPROVE"];

/// Encode one message as a line (with the trailing newline).
pub fn encode<T: Serialize>(msg: &T) -> String {
    let mut s = serde_json::to_string(msg).expect("protocol types always serialize");
    s.push('\n');
    s
}

pub fn decode<'a, T: Deserialize<'a>>(line: &'a str) -> Result<T, String> {
    serde_json::from_str(line.trim_end()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip_as_single_lines() {
        let msgs = vec![
            ServerMsg::Hello { version: 1, pid: 9 },
            ServerMsg::Snapshot {
                prs: vec![Pr {
                    repo: "o/r".into(),
                    number: 1,
                    title: "multi\nline".into(),
                    kind: "review".into(),
                    status: Some("new".into()),
                    ..Pr::default()
                }],
                warnings: vec![],
                auto_actions: vec![],
                polled_at: "2026-12-20T00:00:00Z".into(),
                actions: vec!["Approve".into()],
                has_on_select: false,
                has_submit_review: false,
                interval: 0,
            },
            ServerMsg::Event {
                event: Box::new(Event::StatusChanged {
                    pr: Pr::default(),
                    from: Some("waiting_review".into()),
                    to: Some("ci_failed".into()),
                }),
            },
        ];
        for m in msgs {
            let line = encode(&m);
            assert_eq!(line.matches('\n').count(), 1, "{line}");
            assert_eq!(decode::<ServerMsg>(&line).unwrap(), m);
        }
    }

    #[test]
    fn client_messages_have_stable_json() {
        assert_eq!(encode(&ClientMsg::Refresh), "{\"type\":\"refresh\"}\n");
        let add = ClientMsg::AddRule {
            target: RuleTarget::Author("alice".into()),
            policy: "comment_only".into(),
            review_by: None,
        };
        assert_eq!(
            encode(&add),
            "{\"type\":\"add_rule\",\"target\":{\"field\":\"author\",\"value\":\"alice\"},\"policy\":\"comment_only\",\"review_by\":null}\n"
        );
        assert!(decode::<ClientMsg>("{\"type\":\"nope\"}").is_err());
    }

    /// Sample messages written to `fixtures/`, which the Swift client decodes
    /// in its own tests. Keeps both sides reading the same JSON.
    fn sample_server_messages() -> Vec<ServerMsg> {
        let full = Pr {
            repo: "acme/api".into(),
            number: 42,
            title: "Fix the \"login\" flow\nand more".into(),
            author: "alice".into(),
            url: "https://github.com/acme/api/pull/42".into(),
            updated_at: "2026-12-20T09:00:00Z".into(),
            labels: vec!["bug".into(), "yolo".into()],
            kind: "review".into(),
            status: Some("decide".into()),
            status_label: Some("判断待ち".into()),
            needs_me: true,
            review_requested: true,
            assigned: false,
            head_sha: "abc123".into(),
            policy: Some("comment_only".into()),
            policy_label: Some("コメントのみ".into()),
            rule: Some(RuleRef {
                id: "author-alice".into(),
                guard: false,
                expired: true,
            }),
            verdict: Some(Verdict {
                state: "done".into(),
                reviewed_sha: "abc123".into(),
                must: 1,
                want: 2,
                nit: 0,
                recommend: Some("request_changes".into()),
                report: Some("/tmp/r.md".into()),
                summary: Some("要修正 1 件です。".into()),
                findings: vec![Finding {
                    severity: "must".into(),
                    title: "Null check".into(),
                    path: "src/a.rs".into(),
                    line_start: 10,
                    line_end: Some(12),
                    problem: "p".into(),
                    impact: "i".into(),
                    suggestion: "s".into(),
                }],
            }),
            actions: vec!["Approve".into(), "まとめコメント".into()],
            recommended_action: Some("まとめコメント".into()),
            summary_action: Some("まとめを作る".into()),
            auto_merge: Some("SQUASH".into()),
            running: vec!["Approve".into()],
            about: Some(About {
                body: "## 背景\n\n- [x] 直した".into(),
                base: "main".into(),
                head: "fix/login".into(),
                additions: 120,
                deletions: 30,
                changed_files: 2,
                files: vec!["src/a.rs".into(), "src/b.rs".into()],
            }),
        };
        let assigned = Pr {
            repo: "acme/web".into(),
            number: 7,
            title: "日本語のタイトル".into(),
            author: "bob".into(),
            url: "https://github.com/acme/web/pull/7".into(),
            updated_at: "2026-12-19T01:02:03Z".into(),
            kind: "assigned".into(),
            assigned: true,
            head_sha: "def456".into(),
            ..Pr::default()
        };
        let action = AutoAction {
            at: "2026-12-20T09:10:11.123456789+00:00".into(),
            repo: "acme/api".into(),
            number: 42,
            action: "approve".into(),
            policy: "approve_always".into(),
            rule: "repo-acme-api".into(),
            sha: "abc123".into(),
            note: "".into(),
        };
        vec![
            ServerMsg::Hello {
                version: PROTOCOL_VERSION,
                pid: 4242,
            },
            ServerMsg::Snapshot {
                prs: vec![full.clone(), assigned.clone()],
                warnings: vec!["rule 'old' is past its review_by".into()],
                auto_actions: vec![action.clone()],
                polled_at: "2026-12-20T09:10:11.123456789+00:00".into(),
                actions: vec!["Open in browser".into()],
                has_on_select: true,
                has_submit_review: true,
                interval: 120,
            },
            ServerMsg::Event {
                event: Box::new(Event::NewPr { pr: full.clone() }),
            },
            ServerMsg::Event {
                event: Box::new(Event::Removed { pr: assigned }),
            },
            ServerMsg::Event {
                event: Box::new(Event::StatusChanged {
                    pr: full,
                    from: None,
                    to: Some("decide".into()),
                }),
            },
            ServerMsg::Event {
                event: Box::new(Event::AutoAction { action }),
            },
            ServerMsg::PollError {
                message: "gh: HTTP 502".into(),
            },
            ServerMsg::Ack {
                ok: false,
                message: "no action named 'nope'".into(),
            },
        ]
    }

    fn sample_client_messages() -> Vec<ClientMsg> {
        vec![
            ClientMsg::Refresh,
            ClientMsg::RunAction {
                repo: "acme/api".into(),
                number: 42,
                action: "Open in browser".into(),
            },
            ClientMsg::AddRule {
                target: RuleTarget::Author("alice".into()),
                policy: "comment_only".into(),
                review_by: Some("2027-01-19".into()),
            },
            ClientMsg::Select {
                repo: "acme/api".into(),
                number: 42,
            },
            ClientMsg::AddRule {
                target: RuleTarget::Label("yolo".into()),
                policy: "ask".into(),
                review_by: None,
            },
            ClientMsg::SubmitReview {
                repo: "acme/api".into(),
                number: 42,
                review: ReviewDraft {
                    sha: "abc123".into(),
                    event: "REQUEST_CHANGES".into(),
                    body: "要修正 1 件です。".into(),
                    comments: vec![
                        InlineComment {
                            path: "src/a.rs".into(),
                            line_start: 10,
                            line_end: Some(12),
                            body: "Null check".into(),
                        },
                        InlineComment {
                            path: "src/b.rs".into(),
                            line_start: 3,
                            line_end: None,
                            body: "命名".into(),
                        },
                    ],
                },
            },
        ]
    }

    /// Compare `fixtures/<name>` with `lines`, or rewrite it when
    /// `UPDATE_FIXTURES=1`.
    fn check_fixture(name: &str, lines: String) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, &lines).unwrap();
            return;
        }
        let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            on_disk,
            lines,
            "{} is out of date; run `UPDATE_FIXTURES=1 cargo test -p ghrw-proto` and commit it",
            path.display()
        );
    }

    #[test]
    fn fixtures_match_the_types() {
        let server: Vec<ServerMsg> = sample_server_messages();
        let text: String = server.iter().map(encode).collect();
        for line in text.lines() {
            decode::<ServerMsg>(line).unwrap();
        }
        check_fixture("server.jsonl", text);
        let client: String = sample_client_messages().iter().map(encode).collect();
        check_fixture("client.jsonl", client);
    }
}
