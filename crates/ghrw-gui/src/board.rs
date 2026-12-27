//! What the list shows: tabs, order, filters. The same rules as the macOS
//! app's `Board.swift` and `Narrow.swift`; `fixtures/board.json` holds cases
//! that both test suites run.

use chrono::{DateTime, Utc};
use ghrw_core::status::{self, Status};
use ghrw_proto::{AutoAction, Pr, Verdict};
use std::cmp::Reverse;
use std::collections::HashMap;

/// The latest snapshot from the daemon.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Board {
    pub prs: Vec<Pr>,
    pub warnings: Vec<String>,
    pub auto_actions: Vec<AutoAction>,
    /// RFC 3339; empty before the first poll.
    pub polled_at: String,
    pub has_on_select: bool,
    pub has_submit_review: bool,
    /// Seconds between polls; 0 when the daemon is too old to say.
    pub interval: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Today,
    Review,
    Mine,
    Auto,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Today, Tab::Review, Tab::Mine, Tab::Auto];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Today => "今やること",
            Tab::Review => "レビュー依頼",
            Tab::Mine => "自分の PR",
            Tab::Auto => "自動",
        }
    }

    fn contains(self, pr: &Pr) -> bool {
        match self {
            Tab::Today => pr.needs_me,
            Tab::Review => pr.kind != "mine",
            Tab::Mine => pr.kind == "mine",
            Tab::Auto => false,
        }
    }
}

/// Only PRs updated recently.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeFilter {
    #[default]
    All,
    Day,
    Week,
}

impl TimeFilter {
    pub const ALL: [TimeFilter; 3] = [TimeFilter::All, TimeFilter::Day, TimeFilter::Week];

    pub fn label(self) -> &'static str {
        match self {
            TimeFilter::All => "全部",
            TimeFilter::Day => "24h",
            TimeFilter::Week => "7d",
        }
    }

    pub fn next(self) -> Self {
        match self {
            TimeFilter::All => TimeFilter::Day,
            TimeFilter::Day => TimeFilter::Week,
            TimeFilter::Week => TimeFilter::All,
        }
    }

    /// PRs whose time cannot be read are kept.
    fn contains(self, pr: &Pr, now: DateTime<Utc>) -> bool {
        let hours = match self {
            TimeFilter::All => return true,
            TimeFilter::Day => 24,
            TimeFilter::Week => 24 * 7,
        };
        parse_time(&pr.updated_at).is_none_or(|t| (now - t).num_seconds() < hours * 3600)
    }
}

/// Search text, author and repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Narrow {
    /// Words that must all appear in the PR's number, author, repository,
    /// title, labels or status.
    pub text: String,
    pub author: Option<String>,
    /// `owner/repo`.
    pub repo: Option<String>,
}

impl Narrow {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.author.is_none() && self.repo.is_none()
    }

    fn matches_pr(&self, pr: &Pr) -> bool {
        let mut texts: Vec<&str> = vec![&pr.title, pr.status_label.as_deref().unwrap_or("")];
        texts.extend(pr.labels.iter().map(String::as_str));
        self.matches(&pr.repo, pr.number, Some(&pr.author), &texts)
    }

    /// The history has no author or title; `pr` is `None` once the PR has
    /// left the lists.
    fn matches_action(&self, a: &AutoAction, pr: Option<&Pr>) -> bool {
        let title = pr.map_or("", |p| p.title.as_str());
        self.matches(
            &a.repo,
            a.number,
            pr.map(|p| p.author.as_str()),
            &[&a.action, &a.rule, &a.note, title],
        )
    }

    fn matches(&self, repo: &str, number: u64, author: Option<&str>, texts: &[&str]) -> bool {
        if self.repo.as_deref().is_some_and(|want| want != repo) {
            return false;
        }
        if let Some(want) = &self.author {
            if !author.is_some_and(|a| a.eq_ignore_ascii_case(want)) {
                return false;
            }
        }
        self.text.split_whitespace().all(|word| {
            // `#123` is a number and nothing else.
            if word.starts_with('#') {
                return format!("#{number}").starts_with(word);
            }
            let word = word.to_lowercase();
            number.to_string().starts_with(&word)
                || [repo, author.unwrap_or("")]
                    .iter()
                    .chain(texts)
                    .any(|t| t.to_lowercase().contains(&word))
        })
    }
}

/// Everything that decides which rows show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    pub tab: Tab,
    pub filter: TimeFilter,
    /// Only PRs Claude has written a summary for.
    pub summary_only: bool,
    pub narrow: Narrow,
}

/// An author or repository to narrow to, with how many rows it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub count: usize,
}

impl Board {
    /// The rows of the tab: ones that need the viewer first, then by status,
    /// then most recently updated.
    pub fn rows(&self, shown: &Shown, now: DateTime<Utc>) -> Vec<&Pr> {
        let mut rows: Vec<&Pr> = self
            .prs
            .iter()
            .filter(|pr| {
                shown.tab.contains(pr)
                    && shown.filter.contains(pr, now)
                    && (!shown.summary_only || pr.verdict.as_ref().is_some_and(has_summary))
                    && shown.narrow.matches_pr(pr)
            })
            .collect();
        rows.sort_by_key(|pr| {
            (
                !pr.needs_me,
                status_rank(pr),
                Reverse(pr.updated_at.as_str()),
            )
        });
        rows
    }

    /// The history, newest first as the daemon sends it. Not filtered by time.
    pub fn auto_rows(&self, narrow: &Narrow) -> Vec<&AutoAction> {
        let prs = self.by_id();
        self.auto_actions
            .iter()
            .filter(|a| {
                narrow.is_empty()
                    || narrow.matches_action(a, prs.get(&(&*a.repo, a.number)).copied())
            })
            .collect()
    }

    /// How many rows `tab` has under the filters.
    pub fn count(&self, tab: Tab, shown: &Shown, now: DateTime<Utc>) -> usize {
        if tab == Tab::Auto {
            return self.auto_rows(&shown.narrow).len();
        }
        let shown = Shown {
            tab,
            ..shown.clone()
        };
        self.rows(&shown, now).len()
    }

    /// For the tray: not narrowed by any filter.
    pub fn needs_me(&self) -> usize {
        self.prs.iter().filter(|pr| pr.needs_me).count()
    }

    /// Authors in the tab. The current author is not applied, so the menu can
    /// switch to another one.
    pub fn authors(&self, shown: &Shown, now: DateTime<Utc>) -> Vec<Choice> {
        let mut shown = shown.clone();
        shown.narrow.author = None;
        if shown.tab == Tab::Auto {
            let prs = self.by_id();
            return choices(
                self.auto_rows(&shown.narrow)
                    .iter()
                    .filter_map(|a| prs.get(&(&*a.repo, a.number)))
                    .map(|pr| pr.author.as_str()),
            );
        }
        choices(self.rows(&shown, now).iter().map(|pr| pr.author.as_str()))
    }

    /// Repositories in the tab, likewise.
    pub fn repos(&self, shown: &Shown, now: DateTime<Utc>) -> Vec<Choice> {
        let mut shown = shown.clone();
        shown.narrow.repo = None;
        if shown.tab == Tab::Auto {
            let rows = self.auto_rows(&shown.narrow);
            return choices(rows.iter().map(|a| a.repo.as_str()));
        }
        choices(self.rows(&shown, now).iter().map(|pr| pr.repo.as_str()))
    }

    fn by_id(&self) -> HashMap<(&str, u64), &Pr> {
        self.prs
            .iter()
            .map(|pr| ((pr.repo.as_str(), pr.number), pr))
            .collect()
    }
}

/// Most rows first, then by name.
fn choices<'a>(names: impl Iterator<Item = &'a str>) -> Vec<Choice> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for name in names {
        *counts.entry(name).or_default() += 1;
    }
    let mut out: Vec<Choice> = counts
        .into_iter()
        .map(|(name, count)| Choice {
            name: name.to_string(),
            count,
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    out
}

fn status_rank(pr: &Pr) -> usize {
    pr.status
        .as_deref()
        .and_then(Status::from_id)
        .and_then(|s| status::ALL.iter().position(|x| *x == s))
        .unwrap_or(usize::MAX)
}

/// Claude finished a review (done, or done and then skipped), so there is a
/// summary to read.
pub fn has_summary(v: &Verdict) -> bool {
    v.state == "done" || v.state == "skipped"
}

/// `repo` without its owner.
pub fn repo_name(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

pub fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// `5 分前`; empty when the time cannot be read.
pub fn ago(s: &str, now: DateTime<Utc>) -> String {
    let Some(t) = parse_time(s) else {
        return String::new();
    };
    let secs = (now - t).num_seconds().max(0);
    match secs {
        0..60 => "たった今".to_string(),
        60..3600 => format!("{} 分前", secs / 60),
        3600..86400 => format!("{} 時間前", secs / 3600),
        _ => format!("{} 日前", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghrw_proto::ServerMsg;
    use serde::Deserialize;

    /// `fixtures/board.json`, which the Swift tests run too.
    #[derive(Deserialize)]
    struct Cases {
        now: String,
        snapshot: ServerMsg,
        cases: Vec<Case>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Case {
        name: String,
        tab: String,
        #[serde(default)]
        filter: Option<String>,
        #[serde(default)]
        summary_only: bool,
        #[serde(default)]
        text: String,
        #[serde(default)]
        author: Option<String>,
        #[serde(default)]
        repo: Option<String>,
        /// `repo#number`, in the order shown.
        rows: Vec<String>,
        /// `name count`.
        #[serde(default)]
        authors: Option<Vec<String>>,
        #[serde(default)]
        repos: Option<Vec<String>>,
    }

    fn board_of(msg: ServerMsg) -> Board {
        match msg {
            ServerMsg::Snapshot {
                prs, auto_actions, ..
            } => Board {
                prs,
                auto_actions,
                ..Board::default()
            },
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn shared_cases() {
        let c: Cases = serde_json::from_str(include_str!("../fixtures/board.json")).unwrap();
        let now = parse_time(&c.now).unwrap();
        let board = board_of(c.snapshot);
        let words = |cs: Vec<Choice>| -> Vec<String> {
            cs.iter()
                .map(|c| format!("{} {}", c.name, c.count))
                .collect()
        };
        for case in c.cases {
            let shown = Shown {
                tab: match case.tab.as_str() {
                    "today" => Tab::Today,
                    "review" => Tab::Review,
                    "mine" => Tab::Mine,
                    "auto" => Tab::Auto,
                    other => panic!("{other}"),
                },
                filter: match case.filter.as_deref() {
                    None | Some("all") => TimeFilter::All,
                    Some("day") => TimeFilter::Day,
                    Some("week") => TimeFilter::Week,
                    Some(other) => panic!("{other}"),
                },
                summary_only: case.summary_only,
                narrow: Narrow {
                    text: case.text,
                    author: case.author,
                    repo: case.repo,
                },
            };
            let rows: Vec<String> = if shown.tab == Tab::Auto {
                let rows = board.auto_rows(&shown.narrow);
                rows.iter()
                    .map(|a| format!("{}#{}", a.repo, a.number))
                    .collect()
            } else {
                let rows = board.rows(&shown, now);
                rows.iter()
                    .map(|p| format!("{}#{}", p.repo, p.number))
                    .collect()
            };
            assert_eq!(rows, case.rows, "{}", case.name);
            assert_eq!(
                board.count(shown.tab, &shown, now),
                rows.len(),
                "{}",
                case.name
            );
            if let Some(want) = case.authors {
                assert_eq!(words(board.authors(&shown, now)), want, "{}", case.name);
            }
            if let Some(want) = case.repos {
                assert_eq!(words(board.repos(&shown, now)), want, "{}", case.name);
            }
        }
    }

    #[test]
    fn the_tray_count_ignores_filters() {
        let mut board = Board::default();
        for (n, needs_me) in [(1, true), (2, false), (3, true)] {
            board.prs.push(Pr {
                number: n,
                needs_me,
                ..Pr::default()
            });
        }
        assert_eq!(board.needs_me(), 2);
    }

    #[test]
    fn ago_reads_both_time_formats() {
        let now = parse_time("2026-12-20T12:00:00Z").unwrap();
        assert_eq!(ago("2026-12-20T11:59:30Z", now), "たった今");
        assert_eq!(ago("2026-12-20T11:15:00Z", now), "45 分前");
        assert_eq!(ago("2026-12-20T09:10:11.123456789+00:00", now), "2 時間前");
        assert_eq!(ago("2026-12-16T00:00:00Z", now), "4 日前");
        assert_eq!(ago("2026-12-20T12:00:30Z", now), "たった今", "clock skew");
        assert_eq!(ago("?", now), "");
    }

    #[test]
    fn repo_names() {
        assert_eq!(repo_name("acme/web"), "web");
        assert_eq!(repo_name("web"), "web");
    }
}
