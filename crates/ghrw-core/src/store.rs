//! SQLite persistence of [`WatchState`] between runs, so PRs that arrive while
//! the watcher is stopped still fire hooks, and `on_poll` hooks do not run a
//! second time after a restart.
//!
//! The database lives at `$XDG_STATE_HOME/gh-review-watcher/state.db`
//! (default `~/.local/state/gh-review-watcher/state.db`) on every platform.

use crate::github::{AuthorInfo, LabelInfo, PrDetail, PrKind, PullRequest, RepoInfo};
use crate::poll::{StatusChange, WatchState};
use crate::status::Status;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

const SCHEMA_VERSION: i64 = 2;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS prs (
    repo             TEXT    NOT NULL,
    number           INTEGER NOT NULL,
    title            TEXT    NOT NULL,
    url              TEXT    NOT NULL,
    author           TEXT    NOT NULL,
    labels           TEXT    NOT NULL,  -- JSON array of {name, color}
    kind             TEXT    NOT NULL,  -- review | mine | assigned
    status           TEXT,              -- status id, NULL for assigned-only
    head_sha         TEXT    NOT NULL,
    review_requested INTEGER NOT NULL,
    assigned         INTEGER NOT NULL,
    updated_at       TEXT    NOT NULL,
    PRIMARY KEY (repo, number)
);
CREATE TABLE IF NOT EXISTS hook_runs (
    repo   TEXT    NOT NULL,
    number INTEGER NOT NULL,
    hook   TEXT    NOT NULL,
    PRIMARY KEY (repo, number, hook)
);
CREATE TABLE IF NOT EXISTS status_changes (
    id          INTEGER PRIMARY KEY,
    at          TEXT    NOT NULL,
    repo        TEXT    NOT NULL,
    number      INTEGER NOT NULL,
    title       TEXT    NOT NULL,
    kind        TEXT    NOT NULL,
    from_status TEXT,
    to_status   TEXT,
    head_sha    TEXT    NOT NULL
);
-- Version 2: what automation did on its own (comment, approve, ...).
CREATE TABLE IF NOT EXISTS auto_actions (
    id      INTEGER PRIMARY KEY,
    at      TEXT    NOT NULL,
    repo    TEXT    NOT NULL,
    number  INTEGER NOT NULL,
    action  TEXT    NOT NULL,
    policy  TEXT    NOT NULL,
    rule    TEXT    NOT NULL,
    sha     TEXT    NOT NULL,
    note    TEXT    NOT NULL
);
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("state")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("gh-review-watcher").join("state.db")
}

pub struct Store {
    conn: Connection,
}

fn kind_from_id(id: &str) -> PrKind {
    match id {
        "mine" => PrKind::Mine,
        "assigned" => PrKind::Assignee,
        _ => PrKind::Review,
    }
}

impl Store {
    /// Open (creating if needed) the database at `path`.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
        }
        let conn = Connection::open(path)
            .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
        // The watcher and `record-action` can write at the same time.
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        Self::init(Connection::open_in_memory().map_err(|e| e.to_string())?)
    }

    fn init(conn: Connection) -> Result<Self, String> {
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if version > SCHEMA_VERSION {
            return Err(format!(
                "state.db schema {version} is newer than this build ({SCHEMA_VERSION})"
            ));
        }
        conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(|e| e.to_string())?;
        Ok(Self { conn })
    }

    /// Load the state the last run saved. A new database gives an unseeded
    /// state, so the first poll only seeds it.
    pub fn load(&self) -> Result<WatchState, String> {
        let err = |e: rusqlite::Error| e.to_string();
        let mut state = WatchState::new();
        state.seeded = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'seeded'", [], |r| {
                r.get::<_, String>(0)
            })
            .map(|v| v == "1")
            .unwrap_or(false);

        let mut stmt = self
            .conn
            .prepare(
                "SELECT repo, number, title, url, author, labels, kind, status, head_sha,
                        review_requested, assigned, updated_at FROM prs",
            )
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| {
                let labels: String = r.get(5)?;
                let kind: String = r.get(6)?;
                let status: Option<String> = r.get(7)?;
                Ok(PullRequest {
                    repository: RepoInfo {
                        name_with_owner: r.get(0)?,
                    },
                    number: r.get::<_, i64>(1)? as u64,
                    title: r.get(2)?,
                    url: r.get(3)?,
                    author: AuthorInfo { login: r.get(4)? },
                    labels: serde_json::from_str::<Vec<StoredLabel>>(&labels)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|l| LabelInfo {
                            name: l.name,
                            color: l.color,
                        })
                        .collect(),
                    kind: kind_from_id(&kind),
                    status: status.as_deref().and_then(Status::from_id),
                    policy: None,
                    rule: None,
                    verdict: None,
                    detail: PrDetail {
                        head_sha: r.get(8)?,
                        ..PrDetail::default()
                    },
                    review_requested: r.get(9)?,
                    assigned: r.get(10)?,
                    updated_at: r.get(11)?,
                })
            })
            .map_err(err)?;
        for pr in rows {
            let pr = pr.map_err(err)?;
            state.prs.insert(crate::poll::key_of(&pr), pr);
        }

        let mut stmt = self
            .conn
            .prepare("SELECT repo, number, hook FROM hook_runs")
            .map_err(err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?))
            })
            .map_err(err)?;
        for row in rows {
            state.executed_poll.insert(row.map_err(err)?);
        }
        Ok(state)
    }

    /// Replace the saved state with `state` and append its status changes to
    /// the history, in one transaction.
    pub fn save(&mut self, state: &WatchState) -> Result<(), String> {
        let err = |e: rusqlite::Error| e.to_string();
        let tx = self.conn.transaction().map_err(err)?;
        tx.execute("DELETE FROM prs", []).map_err(err)?;
        tx.execute("DELETE FROM hook_runs", []).map_err(err)?;
        {
            let mut ins = tx
                .prepare(
                    "INSERT INTO prs (repo, number, title, url, author, labels, kind, status,
                        head_sha, review_requested, assigned, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )
                .map_err(err)?;
            for pr in state.prs.values() {
                let labels: Vec<StoredLabel> = pr
                    .labels
                    .iter()
                    .map(|l| StoredLabel {
                        name: l.name.clone(),
                        color: l.color.clone(),
                    })
                    .collect();
                ins.execute(params![
                    pr.repo(),
                    pr.number as i64,
                    pr.title,
                    pr.url,
                    pr.author(),
                    serde_json::to_string(&labels).unwrap_or_else(|_| "[]".into()),
                    pr.kind.id(),
                    pr.status.map(|s| s.id()),
                    pr.detail.head_sha,
                    pr.review_requested,
                    pr.assigned,
                    pr.updated_at,
                ])
                .map_err(err)?;
            }
            let mut ins = tx
                .prepare("INSERT INTO hook_runs (repo, number, hook) VALUES (?1, ?2, ?3)")
                .map_err(err)?;
            for (repo, number, hook) in &state.executed_poll {
                ins.execute(params![repo, *number as i64, hook])
                    .map_err(err)?;
            }
            let mut ins = tx
                .prepare(
                    "INSERT INTO status_changes
                        (at, repo, number, title, kind, from_status, to_status, head_sha)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )
                .map_err(err)?;
            let now = chrono::Utc::now().to_rfc3339();
            for StatusChange { pr, from, to } in &state.last_changes {
                ins.execute(params![
                    now,
                    pr.repo(),
                    pr.number as i64,
                    pr.title,
                    pr.kind.id(),
                    from.map(|s| s.id()),
                    to.map(|s| s.id()),
                    pr.detail.head_sha,
                ])
                .map_err(err)?;
            }
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('seeded', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [if state.seeded { "1" } else { "0" }],
        )
        .map_err(err)?;
        tx.commit().map_err(err)
    }

    /// Most recent status changes, newest first.
    pub fn recent_changes(&self, limit: usize) -> Result<Vec<ChangeRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT at, repo, number, from_status, to_status FROM status_changes
                 ORDER BY id DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                let from: Option<String> = r.get(3)?;
                let to: Option<String> = r.get(4)?;
                Ok(ChangeRecord {
                    at: r.get(0)?,
                    repo: r.get(1)?,
                    number: r.get::<_, i64>(2)? as u64,
                    from: from.as_deref().and_then(Status::from_id),
                    to: to.as_deref().and_then(Status::from_id),
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }
}

/// One row of the status change history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRecord {
    /// RFC 3339 time the change was saved.
    pub at: String,
    pub repo: String,
    pub number: u64,
    pub from: Option<Status>,
    pub to: Option<Status>,
}

/// Something automation did on its own, recorded by the hook that did it
/// (`gh-review-watcher record-action`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoAction {
    /// RFC 3339; filled in by [`Store::record_action`] when empty.
    pub at: String,
    pub repo: String,
    pub number: u64,
    /// e.g. `comment`, `approve`, `skip`.
    pub action: String,
    pub policy: String,
    pub rule: String,
    /// The commit the action was pinned to.
    pub sha: String,
    /// Free text, e.g. a comment URL or why it was skipped.
    pub note: String,
}

impl Store {
    pub fn record_action(&self, a: &AutoAction) -> Result<(), String> {
        let at = if a.at.is_empty() {
            chrono::Utc::now().to_rfc3339()
        } else {
            a.at.clone()
        };
        self.conn
            .execute(
                "INSERT INTO auto_actions (at, repo, number, action, policy, rule, sha, note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    at,
                    a.repo,
                    a.number as i64,
                    a.action,
                    a.policy,
                    a.rule,
                    a.sha,
                    a.note
                ],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Most recent automatic actions, newest first.
    pub fn recent_actions(&self, limit: usize) -> Result<Vec<AutoAction>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT at, repo, number, action, policy, rule, sha, note FROM auto_actions
                 ORDER BY id DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                Ok(AutoAction {
                    at: r.get(0)?,
                    repo: r.get(1)?,
                    number: r.get::<_, i64>(2)? as u64,
                    action: r.get(3)?,
                    policy: r.get(4)?,
                    rule: r.get(5)?,
                    sha: r.get(6)?,
                    note: r.get(7)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredLabel {
    name: String,
    #[serde(default)]
    color: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ActionCommand, Config};

    fn pr(number: u64, kind: PrKind, status: Option<Status>) -> PullRequest {
        PullRequest {
            repository: RepoInfo {
                name_with_owner: "o/r".into(),
            },
            number,
            title: format!("PR {number}"),
            url: format!("https://github.com/o/r/pull/{number}"),
            author: AuthorInfo {
                login: "alice".into(),
            },
            labels: vec![LabelInfo {
                name: "yolo".into(),
                color: "ff0000".into(),
            }],
            kind,
            status,
            review_requested: kind == PrKind::Review,
            assigned: kind == PrKind::Assignee,
            updated_at: "2026-12-20T00:00:00Z".into(),
            detail: PrDetail {
                head_sha: format!("sha{number}"),
                ..PrDetail::default()
            },
            ..PullRequest::default()
        }
    }

    fn cfg() -> Config {
        Config {
            on_poll: vec![ActionCommand {
                name: "p".into(),
                command: "true".into(),
                when: None,
                recommend: Vec::new(),
            }],
            ..Config::default()
        }
    }

    #[test]
    fn new_database_is_unseeded() {
        let store = Store::open_in_memory().unwrap();
        let st = store.load().unwrap();
        assert!(!st.seeded && st.prs.is_empty());
    }

    #[test]
    fn round_trips_state() {
        let mut store = Store::open_in_memory().unwrap();
        let mut st = WatchState::new();
        let prs = [
            pr(1, PrKind::Review, Some(Status::New)),
            pr(2, PrKind::Mine, Some(Status::CiFailed)),
            pr(3, PrKind::Assignee, None),
        ];
        st.observe(&prs, &cfg());
        st.observe(&prs, &cfg()); // runs on_poll for #1
        store.save(&st).unwrap();

        let loaded = store.load().unwrap();
        assert!(loaded.seeded);
        assert_eq!(loaded.executed_poll, st.executed_poll);
        assert_eq!(loaded.prs.len(), 3);
        for p in &prs {
            let got = &loaded.prs[&crate::poll::key_of(p)];
            assert_eq!(got.kind, p.kind);
            assert_eq!(got.status, p.status);
            assert_eq!(got.title, p.title);
            assert_eq!(got.labels, p.labels);
            assert_eq!(got.detail.head_sha, p.detail.head_sha);
            assert_eq!(
                (got.review_requested, got.assigned),
                (p.review_requested, p.assigned)
            );
        }
    }

    #[test]
    fn restart_does_not_rerun_on_poll() {
        let mut store = Store::open_in_memory().unwrap();
        let prs = [pr(1, PrKind::Review, Some(Status::New))];
        let mut st = WatchState::new();
        st.observe(&prs, &cfg());
        assert_eq!(st.observe(&prs, &cfg()).on_poll.len(), 1);
        store.save(&st).unwrap();

        let mut restarted = store.load().unwrap();
        assert!(restarted.observe(&prs, &cfg()).on_poll.is_empty());
    }

    #[test]
    fn status_changes_are_appended_to_history() {
        let mut store = Store::open_in_memory().unwrap();
        let mut st = WatchState::new();
        st.observe(&[pr(2, PrKind::Mine, Some(Status::WaitingReview))], &cfg());
        store.save(&st).unwrap();
        st.observe(&[pr(2, PrKind::Mine, Some(Status::CiFailed))], &cfg());
        store.save(&st).unwrap();
        st.observe(&[pr(2, PrKind::Mine, Some(Status::Ready))], &cfg());
        store.save(&st).unwrap();

        let hist = store.recent_changes(10).unwrap();
        let steps: Vec<_> = hist.iter().map(|h| (h.from, h.to)).collect();
        assert_eq!(
            steps,
            vec![
                (Some(Status::CiFailed), Some(Status::Ready)),
                (Some(Status::WaitingReview), Some(Status::CiFailed)),
            ]
        );
    }

    #[test]
    fn opens_file_and_creates_parent_dir() {
        let dir = std::env::temp_dir().join(format!("ghrw-store-test-{}", std::process::id()));
        let path = dir.join("nested").join("state.db");
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::open(&path).unwrap();
        let mut st = WatchState::new();
        st.observe(&[pr(1, PrKind::Review, None)], &cfg());
        store.save(&st).unwrap();
        drop(store);
        assert!(Store::open(&path).unwrap().load().unwrap().seeded);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn records_auto_actions_newest_first() {
        let store = Store::open_in_memory().unwrap();
        for (n, action) in [(1, "comment"), (1, "approve")] {
            store
                .record_action(&AutoAction {
                    repo: "o/r".into(),
                    number: n,
                    action: action.into(),
                    policy: "comment_then_approve".into(),
                    rule: "payments".into(),
                    sha: "abc".into(),
                    ..AutoAction::default()
                })
                .unwrap();
        }
        let got = store.recent_actions(10).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].action, "approve");
        assert!(!got[0].at.is_empty());
    }

    #[test]
    fn upgrades_version_1_database() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE prs (repo TEXT); PRAGMA user_version = 1;")
            .unwrap();
        let store = Store::init(conn).unwrap();
        assert!(store.recent_actions(1).unwrap().is_empty());
    }

    #[test]
    fn refuses_newer_schema() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        assert!(Store::init(conn).is_err());
    }
}
