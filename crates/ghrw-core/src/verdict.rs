//! Claude's review verdicts, written by the review hook and read by the core.
//!
//! A review hook writes `<state dir>/reviews/<owner>-<repo>-<number>.json`:
//!
//! ```json
//! {"state": "done", "reviewed_sha": "abc123", "must": 1, "want": 2, "nit": 0,
//!  "recommend": "comment", "report": "https://..."}
//! ```
//!
//! `state` is `reviewing` while the review runs (write it first, so the list
//! shows "レビュー中") and `done` when finished; it defaults to `done`.
//! `must` / `want` / `nit` may be counts or arrays of findings.

use crate::github::PullRequest;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictState {
    Reviewing,
    #[default]
    Done,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Verdict {
    pub state: VerdictState,
    pub reviewed_sha: String,
    pub must: u32,
    pub want: u32,
    pub nit: u32,
    pub recommend: Option<String>,
    pub report: Option<String>,
}

impl Verdict {
    /// Short form for lists, e.g. `M1 W2 N0`.
    pub fn summary(&self) -> String {
        match self.state {
            VerdictState::Reviewing => "…".to_string(),
            VerdictState::Done => format!("M{} W{} N{}", self.must, self.want, self.nit),
        }
    }

    pub fn is_for(&self, head_sha: &str) -> bool {
        !self.reviewed_sha.is_empty() && self.reviewed_sha == head_sha
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CountOrList {
    Count(u32),
    List(Vec<serde_json::Value>),
}

impl CountOrList {
    fn count(self) -> u32 {
        match self {
            CountOrList::Count(n) => n,
            CountOrList::List(v) => v.len() as u32,
        }
    }
}

#[derive(Deserialize)]
struct RawVerdict {
    #[serde(default)]
    state: VerdictState,
    #[serde(default)]
    reviewed_sha: String,
    must: Option<CountOrList>,
    want: Option<CountOrList>,
    nit: Option<CountOrList>,
    recommend: Option<String>,
    report: Option<String>,
}

pub fn parse(json: &str) -> Result<Verdict, String> {
    let r: RawVerdict = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let n = |c: Option<CountOrList>| c.map(CountOrList::count).unwrap_or(0);
    Ok(Verdict {
        state: r.state,
        reviewed_sha: r.reviewed_sha,
        must: n(r.must),
        want: n(r.want),
        nit: n(r.nit),
        recommend: r.recommend,
        report: r.report,
    })
}

pub fn reviews_dir() -> PathBuf {
    crate::store::default_path().with_file_name("reviews")
}

/// File name for a PR's verdict: `owner-repo-number.json`.
pub fn file_name(pr: &PullRequest) -> String {
    format!("{}-{}.json", pr.repo().replace('/', "-"), pr.number)
}

/// Read the verdict for `pr` from `dir`, if a readable one exists.
pub fn load(dir: &Path, pr: &PullRequest) -> Option<Verdict> {
    let path = dir.join(file_name(pr));
    let text = std::fs::read_to_string(&path).ok()?;
    match parse(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            crate::log::log(&format!("Ignoring {}: {e}", path.display()));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::RepoInfo;

    #[test]
    fn parses_counts_and_lists() {
        let v =
            parse(r#"{"reviewed_sha":"abc","must":[{"t":"x"}],"want":2,"recommend":"approve"}"#)
                .unwrap();
        assert_eq!((v.must, v.want, v.nit), (1, 2, 0));
        assert_eq!(v.state, VerdictState::Done);
        assert!(v.is_for("abc") && !v.is_for("def"));
        assert_eq!(v.summary(), "M1 W2 N0");
    }

    #[test]
    fn reviewing_state() {
        let v = parse(r#"{"state":"reviewing","reviewed_sha":"abc"}"#).unwrap();
        assert_eq!(v.state, VerdictState::Reviewing);
        assert_eq!(v.summary(), "…");
    }

    #[test]
    fn loads_from_dir_by_pr() {
        let dir = std::env::temp_dir().join(format!("ghrw-verdict-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pr = PullRequest {
            repository: RepoInfo {
                name_with_owner: "o/r".into(),
            },
            number: 7,
            ..PullRequest::default()
        };
        assert_eq!(file_name(&pr), "o-r-7.json");
        assert!(load(&dir, &pr).is_none());
        std::fs::write(dir.join("o-r-7.json"), r#"{"reviewed_sha":"s","nit":3}"#).unwrap();
        assert_eq!(load(&dir, &pr).unwrap().nit, 3);
        std::fs::write(dir.join("o-r-7.json"), "not json").unwrap();
        assert!(load(&dir, &pr).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
