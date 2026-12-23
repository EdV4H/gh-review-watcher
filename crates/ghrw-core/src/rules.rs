//! Automation rules: which review policy applies to a PR.
//!
//! Rules live in `rules.toml` next to `config.toml`. Guards are checked first
//! and always send a PR back to `ask`; then `[[rules]]` from top to bottom, and
//! the first match wins. PRs no rule matches get `[defaults] policy`.
//!
//! ```toml
//! [defaults]
//! policy = "ask"
//!
//! [[guards]]
//! id = "release-pr"
//! author = ["release-bot[bot]"]
//!
//! [[rules]]
//! id = "payments"
//! any = [{ paths = ["**/core-payments/**"] }, { title = "(?i)payments" }]
//! policy = "comment_then_approve"
//! review_by = 2027-01-15
//! ```
//!
//! Inside one table every condition must hold (AND); `any` holds when one of
//! its tables does (OR). Rules only apply to review-side PRs.

use crate::github::{PrKind, PullRequest};
use crate::log::log;
use chrono::NaiveDate;
use globset::{Glob, GlobSet, GlobSetBuilder};
use regex::Regex;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How far automation may go on a PR. Fixed to four steps on purpose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    /// Report and ask the viewer what to do (the default).
    #[default]
    Ask,
    /// Post a summary comment if there are findings; ask before approving.
    CommentOnly,
    /// Post a summary comment if there are findings; approve when there is
    /// no `must`, otherwise wait for a fix and approve then.
    CommentThenApprove,
    /// Approve even with `must` findings.
    ApproveAlways,
}

impl Policy {
    pub fn id(&self) -> &'static str {
        match self {
            Policy::Ask => "ask",
            Policy::CommentOnly => "comment_only",
            Policy::CommentThenApprove => "comment_then_approve",
            Policy::ApproveAlways => "approve_always",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Policy::Ask => "確認",
            Policy::CommentOnly => "コメントのみ",
            Policy::CommentThenApprove => "自動",
            Policy::ApproveAlways => "常に Approve",
        }
    }

    /// Automation proceeds without asking the viewer first.
    pub fn is_auto(&self) -> bool {
        !matches!(self, Policy::Ask)
    }

    pub fn from_id(id: &str) -> Option<Policy> {
        [
            Policy::Ask,
            Policy::CommentOnly,
            Policy::CommentThenApprove,
            Policy::ApproveAlways,
        ]
        .into_iter()
        .find(|p| p.id() == id)
    }
}

/// The rule that decided a PR's policy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct RuleMatch {
    pub id: String,
    /// A guard (always `ask`) rather than a rule.
    pub guard: bool,
    /// `review_by` has passed: the rule still applies but should be reviewed.
    pub expired: bool,
}

// ---------------------------------------------------------------------------
// File format

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesFile {
    #[serde(default)]
    defaults: Defaults,
    #[serde(default)]
    guards: Vec<RuleDef>,
    #[serde(default)]
    rules: Vec<RuleDef>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    #[serde(default)]
    policy: Policy,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDef {
    id: String,
    #[serde(default)]
    author: Vec<String>,
    #[serde(default)]
    repo: Vec<String>,
    #[serde(default)]
    labels: Vec<String>,
    title: Option<String>,
    draft: Option<bool>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    any: Vec<CondDef>,
    policy: Option<Policy>,
    review_by: Option<toml::value::Datetime>,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CondDef {
    #[serde(default)]
    author: Vec<String>,
    #[serde(default)]
    repo: Vec<String>,
    #[serde(default)]
    labels: Vec<String>,
    title: Option<String>,
    draft: Option<bool>,
    #[serde(default)]
    paths: Vec<String>,
}

// ---------------------------------------------------------------------------
// Compiled rules

#[derive(Debug, Default)]
struct Cond {
    author: Vec<String>,
    repo: Option<GlobSet>,
    labels: Vec<String>,
    title: Option<Regex>,
    draft: Option<bool>,
    paths: Option<GlobSet>,
}

fn globs(rule: &str, field: &str, pats: &[String]) -> Result<Option<GlobSet>, String> {
    if pats.is_empty() {
        return Ok(None);
    }
    let mut b = GlobSetBuilder::new();
    for p in pats {
        b.add(Glob::new(p).map_err(|e| format!("rule '{rule}': bad glob in {field} '{p}': {e}"))?);
    }
    b.build()
        .map(Some)
        .map_err(|e| format!("rule '{rule}': {field}: {e}"))
}

impl Cond {
    fn compile(rule: &str, d: CondDef) -> Result<Self, String> {
        Ok(Self {
            author: d.author,
            repo: globs(rule, "repo", &d.repo)?,
            labels: d.labels,
            title: d
                .title
                .map(|t| Regex::new(&t).map_err(|e| format!("rule '{rule}': bad title regex: {e}")))
                .transpose()?,
            draft: d.draft,
            paths: globs(rule, "paths", &d.paths)?,
        })
    }

    fn is_empty(&self) -> bool {
        self.author.is_empty()
            && self.repo.is_none()
            && self.labels.is_empty()
            && self.title.is_none()
            && self.draft.is_none()
            && self.paths.is_none()
    }

    fn matches(&self, pr: &PullRequest) -> bool {
        (self.author.is_empty()
            || self
                .author
                .iter()
                .any(|a| a.eq_ignore_ascii_case(pr.author())))
            && self.repo.as_ref().is_none_or(|g| g.is_match(pr.repo()))
            && (self.labels.is_empty()
                || pr
                    .labels
                    .iter()
                    .any(|l| self.labels.iter().any(|w| w.eq_ignore_ascii_case(&l.name))))
            && self.title.as_ref().is_none_or(|r| r.is_match(&pr.title))
            && self.draft.is_none_or(|d| d == pr.detail.is_draft)
            && self
                .paths
                .as_ref()
                .is_none_or(|g| pr.detail.files.iter().any(|f| g.is_match(f)))
    }
}

#[derive(Debug)]
struct Rule {
    id: String,
    cond: Cond,
    any: Vec<Cond>,
    policy: Option<Policy>,
    review_by: Option<NaiveDate>,
}

impl Rule {
    fn compile(d: RuleDef) -> Result<Self, String> {
        let id = d.id.clone();
        let review_by = d
            .review_by
            .map(|dt| {
                dt.date
                    .and_then(|x| {
                        NaiveDate::from_ymd_opt(x.year.into(), x.month.into(), x.day.into())
                    })
                    .ok_or_else(|| format!("rule '{id}': review_by must be a date like 2027-01-15"))
            })
            .transpose()?;
        let cond = Cond::compile(
            &id,
            CondDef {
                author: d.author,
                repo: d.repo,
                labels: d.labels,
                title: d.title,
                draft: d.draft,
                paths: d.paths,
            },
        )?;
        let any = d
            .any
            .into_iter()
            .map(|c| Cond::compile(&id, c))
            .collect::<Result<Vec<_>, _>>()?;
        if cond.is_empty() && any.iter().all(Cond::is_empty) {
            return Err(format!(
                "rule '{id}' has no conditions and would match every PR"
            ));
        }
        Ok(Self {
            id,
            cond,
            any,
            policy: d.policy,
            review_by,
        })
    }

    fn matches(&self, pr: &PullRequest) -> bool {
        self.cond.matches(pr) && (self.any.is_empty() || self.any.iter().any(|c| c.matches(pr)))
    }

    fn to_match(&self, guard: bool, today: NaiveDate) -> RuleMatch {
        RuleMatch {
            id: self.id.clone(),
            guard,
            expired: self.review_by.is_some_and(|d| today > d),
        }
    }
}

/// A parsed `rules.toml`.
#[derive(Debug, Default)]
pub struct Rules {
    default_policy: Policy,
    guards: Vec<Rule>,
    rules: Vec<Rule>,
}

impl Rules {
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: RulesFile = toml::from_str(text).map_err(|e| format!("rules.toml: {e}"))?;
        let compile = |defs: Vec<RuleDef>| {
            defs.into_iter()
                .map(Rule::compile)
                .collect::<Result<Vec<_>, _>>()
        };
        let rules = Self {
            default_policy: file.defaults.policy,
            guards: compile(file.guards)?,
            rules: compile(file.rules)?,
        };
        let mut seen = std::collections::HashSet::new();
        for r in rules.guards.iter().chain(&rules.rules) {
            if !seen.insert(r.id.as_str()) {
                return Err(format!("rules.toml: duplicate id '{}'", r.id));
            }
        }
        Ok(rules)
    }

    /// The policy and deciding rule for `pr`. `None` for PRs that are not on
    /// the review side, which rules never apply to.
    pub fn evaluate(
        &self,
        pr: &PullRequest,
        today: NaiveDate,
    ) -> Option<(Policy, Option<RuleMatch>)> {
        if pr.kind != PrKind::Review {
            return None;
        }
        if let Some(g) = self.guards.iter().find(|g| g.matches(pr)) {
            return Some((Policy::Ask, Some(g.to_match(true, today))));
        }
        if let Some(r) = self.rules.iter().find(|r| r.matches(pr)) {
            return Some((
                r.policy.unwrap_or(self.default_policy),
                Some(r.to_match(false, today)),
            ));
        }
        Some((self.default_policy, None))
    }

    /// Set `policy` and `rule` on every PR.
    pub fn apply(&self, prs: &mut [PullRequest], today: NaiveDate) {
        for pr in prs {
            match self.evaluate(pr, today) {
                Some((policy, rule)) => {
                    pr.policy = Some(policy);
                    pr.rule = rule;
                }
                None => {
                    pr.policy = None;
                    pr.rule = None;
                }
            }
        }
    }

    /// Ids of rules whose `review_by` has passed.
    pub fn expired(&self, today: NaiveDate) -> Vec<&str> {
        self.guards
            .iter()
            .chain(&self.rules)
            .filter(|r| r.review_by.is_some_and(|d| today > d))
            .map(|r| r.id.as_str())
            .collect()
    }
}

/// What a rule added from a UI matches on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleTarget {
    Author(String),
    Repo(String),
    Label(String),
}

impl RuleTarget {
    fn key(&self) -> (&'static str, &str) {
        match self {
            RuleTarget::Author(v) => ("author", v),
            RuleTarget::Repo(v) => ("repo", v),
            RuleTarget::Label(v) => ("labels", v),
        }
    }

    /// e.g. `author-alice-01`.
    fn base_id(&self) -> String {
        let (key, value) = self.key();
        let mut slug = String::new();
        for c in value.chars() {
            if c.is_ascii_alphanumeric() {
                slug.push(c.to_ascii_lowercase());
            } else if !slug.ends_with('-') {
                slug.push('-');
            }
        }
        format!("{}-{}", key.trim_end_matches('s'), slug.trim_matches('-'))
    }
}

/// Append a `[[rules]]` entry for `target` to the rules file at `path`
/// (creating it if needed) and return the new rule's id. The rule goes last,
/// so existing guards and rules keep priority. Nothing is written if the
/// existing file does not parse.
pub fn append_rule(
    path: &Path,
    target: &RuleTarget,
    policy: Policy,
    review_by: Option<NaiveDate>,
) -> Result<String, String> {
    let current = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Failed to read {}: {e}", path.display())),
    };
    let existing = Rules::parse(&current)?;
    let ids: std::collections::HashSet<&str> = existing
        .guards
        .iter()
        .chain(&existing.rules)
        .map(|r| r.id.as_str())
        .collect();
    let base = target.base_id();
    let id = std::iter::once(base.clone())
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|c| !ids.contains(c.as_str()))
        .expect("an unused id exists");

    let (key, value) = target.key();
    let quote = |s: &str| toml::Value::String(s.to_string()).to_string();
    let mut entry = format!(
        "\n[[rules]]\nid = {}\n{key} = [{}]\npolicy = {}\n",
        quote(&id),
        quote(value),
        quote(policy.id())
    );
    if let Some(d) = review_by {
        entry.push_str(&format!("review_by = {}\n", d.format("%Y-%m-%d")));
    }
    let mut updated = current.clone();
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(&entry);
    Rules::parse(&updated)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, updated)
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
    Ok(id)
}

pub fn rules_path() -> PathBuf {
    crate::config::config_path().with_file_name("rules.toml")
}

/// `rules.toml` reloaded whenever its modification time changes. A file
/// that fails to parse keeps the previous rules in effect.
#[derive(Debug)]
pub struct RulesFileWatch {
    path: PathBuf,
    mtime: Option<SystemTime>,
    pub rules: Rules,
}

impl RulesFileWatch {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            mtime: None,
            rules: Rules::default(),
        }
    }

    /// Reload if the file changed. Returns an error to show the user when a
    /// changed file does not parse.
    pub fn refresh(&mut self) -> Result<(), String> {
        let mtime = mtime(&self.path);
        if mtime == self.mtime {
            return Ok(());
        }
        self.mtime = mtime;
        if mtime.is_none() {
            log(&format!(
                "No rules at {}: every review PR is 'ask'",
                self.path.display()
            ));
            self.rules = Rules::default();
            return Ok(());
        }
        let text = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("Failed to read {}: {e}", self.path.display()))?;
        match Rules::parse(&text) {
            Ok(rules) => {
                log(&format!(
                    "Rules loaded: {} guards, {} rules",
                    rules.guards.len(),
                    rules.rules.len()
                ));
                self.rules = rules;
                Ok(())
            }
            Err(e) => {
                log(&format!("Rules not reloaded: {e}"));
                Err(e)
            }
        }
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::{AuthorInfo, LabelInfo, PrDetail, RepoInfo};

    const EXAMPLE: &str = include_str!("rules_fixture.toml");

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn pr(author: &str, title: &str) -> PullRequest {
        PullRequest {
            repository: RepoInfo {
                name_with_owner: "acme/web".into(),
            },
            title: title.into(),
            author: AuthorInfo {
                login: author.into(),
            },
            kind: PrKind::Review,
            ..PullRequest::default()
        }
    }

    fn with_files(mut p: PullRequest, files: &[&str]) -> PullRequest {
        p.detail = PrDetail {
            files: files.iter().map(|f| f.to_string()).collect(),
            ..p.detail
        };
        p
    }

    fn eval(rules: &Rules, p: &PullRequest) -> (Policy, Option<String>) {
        let (policy, m) = rules.evaluate(p, day("2026-12-20")).unwrap();
        (policy, m.map(|m| m.id))
    }

    /// People copy the published example as is; it must not automate
    /// anything until they edit it.
    #[test]
    fn published_example_asks_for_everything() {
        let text = include_str!("../../../examples/rules.toml");
        let rules = Rules::parse(text).unwrap();
        for author in ["alice", "renovate[bot]"] {
            let p = pr(author, "docs: x");
            let (policy, _) = rules.evaluate(&p, day("2026-12-23")).unwrap();
            assert_eq!(policy, Policy::Ask);
        }
        // The commented-out rules are valid once uncommented.
        let body = &text[text.find("\n[defaults]").unwrap()..];
        let on: String = body
            .lines()
            .map(|l| match l.strip_prefix("# ") {
                Some(r) if r.starts_with("[[") || r.contains(" = ") || r.starts_with("  {") => r,
                Some("]") => "]",
                _ => l,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let on = Rules::parse(&on).unwrap();
        let (policy, _) = on.evaluate(&pr("alice", "x"), day("2026-12-23")).unwrap();
        assert_eq!(policy, Policy::CommentOnly);
    }

    #[test]
    fn example_rules_parse_and_cover_old_exceptions() {
        let rules = Rules::parse(EXAMPLE).unwrap();
        use Policy::*;
        let cases = [
            (
                pr("alice-01", "ダッシュボードの修正"),
                ApproveAlways,
                "alice-dashboard",
            ),
            (pr("alice-01", "fix: typo"), CommentThenApprove, "alice-all"),
            (pr("bob", "anything"), CommentThenApprove, "bob-all"),
            (
                pr("someone", "feat(payments): new page"),
                CommentThenApprove,
                "payments",
            ),
            (
                with_files(
                    pr("someone", "refactor"),
                    &["packages/core-payments/src/a.ts"],
                ),
                CommentThenApprove,
                "payments",
            ),
            (
                with_files(pr("someone", "refactor"), &["packages/core-search/x.ts"]),
                CommentThenApprove,
                "search",
            ),
            (pr("someone", "検索の調整"), CommentThenApprove, "search"),
        ];
        for (p, policy, id) in cases {
            assert_eq!(
                eval(&rules, &p),
                (policy, Some(id.to_string())),
                "{}",
                p.title
            );
        }
        assert_eq!(eval(&rules, &pr("someone", "fix")), (Ask, None));
    }

    #[test]
    fn guards_win_over_rules() {
        let rules = Rules::parse(EXAMPLE).unwrap();
        let mut p = pr("bob", "wip");
        p.detail.is_draft = true;
        let (policy, m) = rules.evaluate(&p, day("2026-12-20")).unwrap();
        assert_eq!(policy, Policy::Ask);
        let m = m.unwrap();
        assert_eq!((m.id.as_str(), m.guard), ("draft", true));
        let release = pr("release-bot[bot]", "Release abc (payments)");
        assert_eq!(
            eval(&rules, &release),
            (Policy::Ask, Some("release-pr".into()))
        );
    }

    #[test]
    fn yolo_label_rule() {
        let rules = Rules::parse(EXAMPLE).unwrap();
        let mut p = pr("someone", "x");
        p.labels = vec![LabelInfo {
            name: "YOLO".into(),
            color: String::new(),
        }];
        assert_eq!(eval(&rules, &p).1.as_deref(), Some("yolo-label"));
    }

    #[test]
    fn rules_skip_own_and_assigned_prs() {
        let rules = Rules::parse(EXAMPLE).unwrap();
        let mut p = pr("alice-01", "x");
        p.kind = PrKind::Mine;
        assert!(rules.evaluate(&p, day("2026-12-20")).is_none());
    }

    #[test]
    fn review_by_marks_rule_expired_but_keeps_it() {
        let rules = Rules::parse(
            "[[rules]]\nid = \"r\"\nauthor = [\"a\"]\npolicy = \"comment_only\"\nreview_by = 2027-01-15\n",
        )
        .unwrap();
        let p = pr("a", "x");
        let (_, m) = rules.evaluate(&p, day("2027-01-15")).unwrap();
        assert!(!m.unwrap().expired, "the day itself is still fine");
        let (policy, m) = rules.evaluate(&p, day("2027-01-16")).unwrap();
        assert_eq!(policy, Policy::CommentOnly);
        assert!(m.unwrap().expired);
        assert_eq!(rules.expired(day("2027-01-16")), vec!["r"]);
    }

    #[test]
    fn rule_without_policy_uses_default() {
        let rules = Rules::parse(
            "[defaults]\npolicy = \"comment_only\"\n[[rules]]\nid = \"r\"\nauthor = [\"a\"]\n",
        )
        .unwrap();
        assert_eq!(eval(&rules, &pr("a", "x")).0, Policy::CommentOnly);
        assert_eq!(eval(&rules, &pr("b", "x")), (Policy::CommentOnly, None));
    }

    #[test]
    fn repo_globs_and_and_semantics() {
        let rules = Rules::parse(
            "[[rules]]\nid = \"r\"\nrepo = [\"acme/*\"]\nauthor = [\"a\"]\npolicy = \"comment_only\"\n",
        )
        .unwrap();
        assert_eq!(eval(&rules, &pr("a", "x")).1.as_deref(), Some("r"));
        assert_eq!(
            eval(&rules, &pr("b", "x")).1,
            None,
            "author must also match"
        );
    }

    #[test]
    fn invalid_rules_are_rejected() {
        for (text, needle) in [
            ("[[rules]]\nid = \"x\"\npolicy = \"ask\"\n", "no conditions"),
            ("[[rules]]\nid = \"x\"\ntitle = \"(\"\n", "regex"),
            ("[[rules]]\nid = \"x\"\nauthor = [\"a\"]\npolicy = \"yolo\"\n", "yolo"),
            ("[[rules]]\nid = \"x\"\nauthr = [\"a\"]\n", "authr"),
            (
                "[[rules]]\nid = \"x\"\nauthor = [\"a\"]\n[[rules]]\nid = \"x\"\nauthor = [\"b\"]\n",
                "duplicate",
            ),
        ] {
            let err = Rules::parse(text).unwrap_err();
            assert!(err.contains(needle), "{needle}: {err}");
        }
    }

    #[test]
    fn append_rule_adds_a_last_rule_with_unique_id() {
        let dir = std::env::temp_dir().join(format!("ghrw-append-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("rules.toml");
        let target = RuleTarget::Author("Alice-01".into());
        let id = append_rule(
            &path,
            &target,
            Policy::CommentThenApprove,
            Some(day("2027-01-20")),
        )
        .unwrap();
        assert_eq!(id, "author-alice-01");
        let id2 = append_rule(&path, &target, Policy::ApproveAlways, None).unwrap();
        assert_eq!(id2, "author-alice-01-2");
        let label = RuleTarget::Label("needs \"review\"".into());
        assert_eq!(
            append_rule(&path, &label, Policy::CommentOnly, None).unwrap(),
            "label-needs-review"
        );

        let rules = Rules::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        // The first matching rule wins, so the earlier one still applies.
        assert_eq!(
            eval(&rules, &pr("alice-01", "x")),
            (Policy::CommentThenApprove, Some("author-alice-01".into()))
        );
        assert!(rules
            .expired(day("2027-01-21"))
            .contains(&"author-alice-01"));

        std::fs::write(&path, "[[rules]]\nid = \"broken\"\n").unwrap();
        assert!(append_rule(&path, &target, Policy::Ask, None).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[[rules]]\nid = \"broken\"\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_watch_reloads_and_keeps_old_rules_on_error() {
        let dir = std::env::temp_dir().join(format!("ghrw-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rules.toml");
        let _ = std::fs::remove_file(&path);
        let mut w = RulesFileWatch::new(path.clone());
        w.refresh().unwrap();
        assert_eq!(eval(&w.rules, &pr("a", "x")), (Policy::Ask, None));

        std::fs::write(
            &path,
            "[[rules]]\nid = \"r\"\nauthor = [\"a\"]\npolicy = \"comment_only\"\n",
        )
        .unwrap();
        w.refresh().unwrap();
        assert_eq!(eval(&w.rules, &pr("a", "x")).0, Policy::CommentOnly);

        // Make sure the mtime moves even on coarse filesystems.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(&path, "[[rules]]\nid = \"r\"\n").unwrap();
        assert!(w.refresh().is_err());
        assert_eq!(eval(&w.rules, &pr("a", "x")).0, Policy::CommentOnly, "kept");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
