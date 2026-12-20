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
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleRef {
    pub id: String,
    pub guard: bool,
    /// Past its `review_by`.
    pub expired: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// `reviewing` or `done`.
    pub state: String,
    pub reviewed_sha: String,
    pub must: u32,
    pub want: u32,
    pub nit: u32,
    pub recommend: Option<String>,
    pub report: Option<String>,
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
    /// Append a rule to rules.toml. `policy` is a policy id.
    AddRule {
        target: RuleTarget,
        policy: String,
        /// `YYYY-MM-DD`; omitted means no review date.
        review_by: Option<String>,
    },
}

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
}
