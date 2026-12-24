//! PR model and fetching through the local `gh` CLI.
//!
//! One poll ([`fetch_prs`]) runs four GraphQL searches side by side: review
//! requests, PRs the viewer already reviewed, the viewer's own PRs, and PRs
//! assigned to the viewer. The responses are merged into [`PullRequest`]s by
//! `merge`, which is pure so it can be tested with fixtures.

use crate::log::log;
use crate::process::output_within;
use crate::rules::{Policy, RuleMatch};
use crate::status::{self, Status};
use crate::verdict::Verdict;
use serde::Deserialize;
use std::collections::HashMap;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

/// Which side of the PR the viewer is on. Every view splits by this first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PrKind {
    /// Someone else's PR that the viewer was asked to review or has reviewed.
    #[default]
    Review,
    /// The viewer's own PR.
    Mine,
    /// Someone else's PR that is only assigned to the viewer.
    Assignee,
}

impl PrKind {
    pub fn label(&self) -> &'static str {
        match self {
            PrKind::Review => "Review",
            PrKind::Mine => "Mine",
            PrKind::Assignee => "Assignee",
        }
    }

    /// Stable id for configs and hook templates (`{kind}`).
    pub fn id(&self) -> &'static str {
        match self {
            PrKind::Review => "review",
            PrKind::Mine => "mine",
            PrKind::Assignee => "assigned",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct PullRequest {
    pub repository: RepoInfo,
    pub number: u64,
    pub title: String,
    pub author: AuthorInfo,
    pub updated_at: String,
    pub url: String,
    pub labels: Vec<LabelInfo>,
    pub kind: PrKind,
    /// A review is currently requested from the viewer (directly or via a team).
    pub review_requested: bool,
    /// The viewer is an assignee.
    pub assigned: bool,
    /// Derived state; `None` for PRs that are only assigned.
    pub status: Option<Status>,
    /// Automation policy from `rules.toml`; `None` outside the review side.
    pub policy: Option<Policy>,
    /// The rule or guard that decided `policy`, if any.
    pub rule: Option<RuleMatch>,
    /// Claude's latest verdict, if a review hook wrote one.
    pub verdict: Option<Verdict>,
    pub detail: PrDetail,
}

/// Raw facts about a PR that [`status::classify`] decides from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct PrDetail {
    pub is_draft: bool,
    pub head_sha: String,
    /// `MERGEABLE`, `CONFLICTING` or `UNKNOWN`.
    pub mergeable: String,
    /// `APPROVED`, `CHANGES_REQUESTED`, `REVIEW_REQUIRED`, or `None` when the
    /// base branch requires no review.
    pub review_decision: Option<String>,
    /// Merge method (`MERGE`, `SQUASH` or `REBASE`) when auto-merge is on.
    pub auto_merge: Option<String>,
    /// Rollup of the head commit's checks: `SUCCESS`, `FAILURE`, `ERROR`,
    /// `PENDING`, `EXPECTED`, or `None` when there are no checks.
    pub ci: Option<String>,
    /// Latest review per reviewer.
    pub reviews: Vec<Review>,
    pub threads: Vec<Thread>,
    /// Paths of the first 100 changed files (for rules with `paths`).
    pub files: Vec<String>,
    /// What the author wrote and how big the change is, for reading only.
    /// `None` until the PR was fetched (the store does not keep it).
    pub about: Option<About>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct About {
    /// The description, as Markdown, cut to [`MAX_BODY`] characters.
    pub body: String,
    pub base: String,
    pub head: String,
    pub additions: u32,
    pub deletions: u32,
    pub changed_files: u32,
}

/// Every snapshot carries every description, so a huge one is cut.
pub const MAX_BODY: usize = 20_000;

fn cut_body(body: String) -> String {
    match body.char_indices().nth(MAX_BODY) {
        Some((at, _)) => format!("{}\n\n…（長いので途中まで）", &body[..at]),
        None => body,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Review {
    pub author: String,
    /// `APPROVED`, `CHANGES_REQUESTED`, `COMMENTED`, `DISMISSED` or `PENDING`.
    pub state: String,
    pub submitted_at: Option<String>,
    /// The commit the review was made on.
    pub commit: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Thread {
    pub resolved: bool,
    /// Author of the last comment, if it still exists.
    pub last_author: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq, Hash)]
pub struct RepoInfo {
    #[serde(rename = "nameWithOwner")]
    pub name_with_owner: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq, Hash)]
pub struct AuthorInfo {
    pub login: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq, Hash)]
pub struct LabelInfo {
    pub name: String,
    #[serde(default)]
    pub color: String,
}

impl PullRequest {
    pub fn repo(&self) -> &str {
        &self.repository.name_with_owner
    }

    pub fn author(&self) -> &str {
        &self.author.login
    }

    /// Format updatedAt for display (truncate to minutes)
    pub fn updated_short(&self) -> &str {
        if self.updated_at.len() >= 16 {
            &self.updated_at[..16]
        } else {
            &self.updated_at
        }
    }

    /// Format labels as comma-separated string
    pub fn labels_str(&self) -> String {
        self.labels
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Whether the PR is in the set the original watcher tracked: review
    /// requests plus assigned PRs. Hooks keep using this set so that adding
    /// the viewer's own and already-reviewed PRs to the list does not change
    /// when `on_new_pr`, `on_poll` and `on_remove` fire.
    pub fn in_hook_scope(&self) -> bool {
        self.review_requested || self.assigned
    }
}

// ---------------------------------------------------------------------------
// GraphQL response

const QUERY: &str = include_str!("prs.graphql");

/// Search queries for one viewer, in the order the response is merged.
pub fn search_queries(login: &str) -> [(&'static str, String); 4] {
    let base = "is:open is:pr archived:false sort:updated-desc";
    [
        ("requested", format!("{base} review-requested:{login}")),
        (
            "reviewed",
            format!("{base} reviewed-by:{login} -author:{login}"),
        ),
        ("mine", format!("{base} author:{login}")),
        ("assigned", format!("{base} assignee:{login}")),
    ]
}

#[cfg(test)]
#[derive(Debug, Deserialize)]
struct Response {
    data: Option<Data>,
    #[serde(default)]
    errors: Vec<GqlError>,
}

#[derive(Debug, Deserialize)]
struct GqlError {
    message: String,
}

#[cfg(test)]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Data {
    rate_limit: Option<RateLimit>,
    // A search that failed as a whole comes back as null next to an error.
    #[serde(default)]
    requested: Option<SearchResult>,
    #[serde(default)]
    reviewed: Option<SearchResult>,
    #[serde(default)]
    mine: Option<SearchResult>,
    #[serde(default)]
    assigned: Option<SearchResult>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimit {
    pub cost: u32,
    pub remaining: u32,
    #[serde(default)]
    pub reset_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchResult {
    issue_count: u64,
    // Search can in theory return non-PR nodes, which come back as `{}`.
    nodes: Vec<Option<RawPr>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPr {
    number: Option<u64>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    head_ref_oid: String,
    body: Option<String>,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    head_ref_name: String,
    #[serde(default)]
    additions: u32,
    #[serde(default)]
    deletions: u32,
    #[serde(default)]
    changed_files: u32,
    #[serde(default)]
    mergeable: String,
    review_decision: Option<String>,
    auto_merge_request: Option<RawAutoMerge>,
    author: Option<AuthorInfo>,
    repository: Option<RepoInfo>,
    labels: Option<Nodes<LabelInfo>>,
    latest_reviews: Option<Nodes<RawReview>>,
    review_threads: Option<Nodes<RawThread>>,
    files: Option<Nodes<RawFile>>,
    commits: Option<Nodes<RawCommitNode>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAutoMerge {
    #[serde(default)]
    merge_method: String,
}

#[derive(Debug, Deserialize)]
struct RawFile {
    path: String,
}

#[derive(Debug, Deserialize)]
struct Nodes<T> {
    #[serde(default = "Vec::new")]
    nodes: Vec<Option<T>>,
}

impl<T> Nodes<T> {
    fn into_vec(self) -> Vec<T> {
        self.nodes.into_iter().flatten().collect()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawReview {
    author: Option<AuthorInfo>,
    #[serde(default)]
    state: String,
    submitted_at: Option<String>,
    commit: Option<RawOid>,
}

#[derive(Debug, Deserialize)]
struct RawOid {
    oid: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawThread {
    #[serde(default)]
    is_resolved: bool,
    comments: Option<Nodes<RawComment>>,
}

#[derive(Debug, Deserialize)]
struct RawComment {
    author: Option<AuthorInfo>,
}

#[derive(Debug, Deserialize)]
struct RawCommitNode {
    commit: RawCommit,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCommit {
    status_check_rollup: Option<RawRollup>,
}

#[derive(Debug, Deserialize)]
struct RawRollup {
    state: String,
}

impl RawPr {
    fn into_pr(self) -> Option<PullRequest> {
        let number = self.number?;
        let repository = self.repository?;
        let ci = self
            .commits
            .and_then(|c| c.into_vec().pop())
            .and_then(|c| c.commit.status_check_rollup)
            .map(|r| r.state);
        let reviews = self
            .latest_reviews
            .map(Nodes::into_vec)
            .unwrap_or_default()
            .into_iter()
            .map(|r| Review {
                author: r.author.map(|a| a.login).unwrap_or_default(),
                state: r.state,
                submitted_at: r.submitted_at,
                commit: r.commit.map(|c| c.oid),
            })
            .collect();
        let threads = self
            .review_threads
            .map(Nodes::into_vec)
            .unwrap_or_default()
            .into_iter()
            .map(|t| Thread {
                resolved: t.is_resolved,
                last_author: t
                    .comments
                    .and_then(|c| c.into_vec().pop())
                    .and_then(|c| c.author)
                    .map(|a| a.login),
            })
            .collect();
        Some(PullRequest {
            repository,
            number,
            title: self.title,
            // Deleted accounts come back as a null author.
            author: self.author.unwrap_or(AuthorInfo {
                login: "ghost".to_string(),
            }),
            updated_at: self.updated_at,
            url: self.url,
            labels: self.labels.map(Nodes::into_vec).unwrap_or_default(),
            kind: PrKind::Review,
            review_requested: false,
            assigned: false,
            status: None,
            policy: None,
            rule: None,
            verdict: None,
            detail: PrDetail {
                is_draft: self.is_draft,
                head_sha: self.head_ref_oid,
                mergeable: self.mergeable,
                review_decision: self.review_decision,
                auto_merge: self.auto_merge_request.map(|a| a.merge_method),
                ci,
                reviews,
                threads,
                files: self
                    .files
                    .map(Nodes::into_vec)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|f| f.path)
                    .collect(),
                about: Some(About {
                    body: cut_body(self.body.unwrap_or_default()),
                    base: self.base_ref_name,
                    head: self.head_ref_name,
                    additions: self.additions,
                    deletions: self.deletions,
                    changed_files: self.changed_files,
                }),
            },
        })
    }
}

/// A parsed poll: the merged PR list and the rate limit it reported.
#[derive(Debug)]
pub struct Fetched {
    pub prs: Vec<PullRequest>,
    pub rate_limit: Option<RateLimit>,
    /// Searches that matched more PRs than one page holds: `(name, total)`.
    pub truncated: Vec<(&'static str, u64)>,
    /// GraphQL errors that came with data, summarized for display. The PRs
    /// they hit are missing from `prs`; the rest is usable.
    pub partial_errors: Vec<String>,
}

/// One line per distinct error message, with a count and a hint for the
/// common SSO case.
fn summarize_errors(errors: &[GqlError]) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    for e in errors {
        match seen.iter_mut().find(|(m, _)| *m == e.message) {
            Some((_, n)) => *n += 1,
            None => seen.push((e.message.clone(), 1)),
        }
    }
    seen.into_iter()
        .map(|(msg, n)| {
            let hint = if msg.contains("SAML") || msg.contains("SSO") {
                "（gh のトークンをその org の SSO で許可してください）"
            } else {
                ""
            };
            format!("GitHub が一部の PR を返しませんでした（{n} 件）: {msg}{hint}")
        })
        .collect()
}

/// One search request's response (see `prs.graphql`).
#[derive(Debug, Deserialize)]
struct SearchResponse {
    data: Option<SearchData>,
    #[serde(default)]
    errors: Vec<GqlError>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchData {
    rate_limit: Option<RateLimit>,
    // Null when the search failed as a whole, next to an error.
    #[serde(default)]
    search: Option<SearchResult>,
}

/// What one search returned. `errors` came with data: the PRs they hit are
/// missing (null nodes), the rest is usable.
#[derive(Debug)]
struct SearchPage {
    result: Option<SearchResult>,
    errors: Vec<GqlError>,
    rate_limit: Option<RateLimit>,
}

fn no_data_error(errors: &[GqlError]) -> String {
    if errors.is_empty() {
        "GraphQL response has no data".to_string()
    } else {
        let msgs: Vec<&str> = errors.iter().map(|e| e.message.as_str()).collect();
        format!("GraphQL error: {}", msgs.join("; "))
    }
}

fn parse_search(json: &str) -> Result<SearchPage, String> {
    let resp: SearchResponse =
        serde_json::from_str(json).map_err(|e| format!("Failed to parse GraphQL JSON: {e}"))?;
    let Some(data) = resp.data else {
        return Err(no_data_error(&resp.errors));
    };
    Ok(SearchPage {
        result: data.search,
        errors: resp.errors,
        rate_limit: data.rate_limit,
    })
}

/// Turn the four searches into PRs for `login`.
///
/// A PR found by several searches appears once. Its kind is `Mine` when the
/// viewer wrote it, `Review` when a review is requested from the viewer or the
/// viewer reviewed it, and `Assignee` otherwise.
fn merge(
    searches: Vec<(&'static str, Option<SearchResult>)>,
    errors: &[GqlError],
    rate_limit: Option<RateLimit>,
    login: &str,
) -> Fetched {
    let mut order: Vec<(String, u64)> = Vec::new();
    let mut by_key: HashMap<(String, u64), PullRequest> = HashMap::new();
    let mut truncated = Vec::new();

    for (name, result) in searches {
        let Some(result) = result else { continue };
        let total = result.issue_count;
        let mut count = 0u64;
        for raw in result.nodes.into_iter().flatten() {
            let Some(pr) = raw.into_pr() else { continue };
            count += 1;
            let key = (pr.repo().to_string(), pr.number);
            let entry = by_key.entry(key.clone()).or_insert_with(|| {
                order.push(key);
                pr
            });
            match name {
                "requested" => entry.review_requested = true,
                "assigned" => entry.assigned = true,
                _ => {}
            }
        }
        if total > count {
            truncated.push((name, total));
        }
    }

    let prs = order
        .into_iter()
        .filter_map(|k| by_key.remove(&k))
        .map(|mut pr| {
            pr.kind = if pr.author().eq_ignore_ascii_case(login) {
                PrKind::Mine
            } else if pr.review_requested || has_review_by(&pr, login) {
                PrKind::Review
            } else {
                PrKind::Assignee
            };
            pr.status = status::classify(&pr, login);
            pr
        })
        .collect();

    Fetched {
        prs,
        rate_limit,
        truncated,
        partial_errors: summarize_errors(errors),
    }
}

/// The four searches in one response (the format of `fixture.json`).
#[cfg(test)]
pub fn parse_response(json: &str, login: &str) -> Result<Fetched, String> {
    let resp: Response =
        serde_json::from_str(json).map_err(|e| format!("Failed to parse GraphQL JSON: {e}"))?;
    let Some(data) = resp.data else {
        return Err(no_data_error(&resp.errors));
    };
    let searches = vec![
        ("requested", data.requested),
        ("reviewed", data.reviewed),
        ("mine", data.mine),
        ("assigned", data.assigned),
    ];
    Ok(merge(searches, &resp.errors, data.rate_limit, login))
}

/// Sum the cost of several requests; the lowest remaining is the one that counts.
fn combine_rate(a: Option<RateLimit>, b: Option<RateLimit>) -> Option<RateLimit> {
    match (a, b) {
        (Some(a), Some(b)) => Some(RateLimit {
            cost: a.cost + b.cost,
            remaining: a.remaining.min(b.remaining),
            reset_at: if b.reset_at.is_empty() {
                a.reset_at
            } else {
                b.reset_at
            },
        }),
        (a, b) => a.or(b),
    }
}

fn has_review_by(pr: &PullRequest, login: &str) -> bool {
    pr.detail
        .reviews
        .iter()
        .any(|r| r.author.eq_ignore_ascii_case(login))
}

// ---------------------------------------------------------------------------
// gh calls

/// `gh` has no time limit of its own, and one request that never gets an
/// answer (say, the network changed under it) would stop polling for good.
const GH_TIMEOUT: Duration = Duration::from_secs(60);

fn run_gh(args: &[&str]) -> Result<String, String> {
    let output = output_within(Command::new("gh").args(args), GH_TIMEOUT)
        .map_err(|e| crate::tools::explain_gh_failure(Some(&e), ""))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(crate::tools::explain_gh_failure(None, &stderr));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Like [`run_gh`], but keeps the output when `gh` exits non-zero because
/// the GraphQL response carried errors next to usable data (for example a
/// PR in an org whose SSO the token is not authorized for).
fn run_gh_graphql(args: &[&str]) -> Result<String, String> {
    let output = output_within(Command::new("gh").args(args), GH_TIMEOUT)
        .map_err(|e| crate::tools::explain_gh_failure(Some(&e), ""))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() || has_data(&stdout) {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(crate::tools::explain_gh_failure(None, &stderr))
}

fn has_data(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("data").map(|d| !d.is_null()))
        .unwrap_or(false)
}

/// The authenticated user's login, looked up once per process.
pub fn viewer_login() -> Result<String, String> {
    static LOGIN: OnceLock<String> = OnceLock::new();
    if let Some(login) = LOGIN.get() {
        return Ok(login.clone());
    }
    let login = run_gh(&["api", "user", "--jq", ".login"])?
        .trim()
        .to_string();
    if login.is_empty() {
        return Err("gh api user returned no login".to_string());
    }
    Ok(LOGIN.get_or_init(|| login).clone())
}

/// Fetch every PR the watcher shows, with statuses, in one GraphQL request.
/// Results per search, tried in order: GitHub answers a query that takes too
/// long with HTTP 502, and a smaller page is cheaper.
const PAGE_SIZES: [u32; 3] = [30, 15, 8];

fn is_timeout(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    e.contains("http 502") || e.contains("http 504") || e.contains("timeout")
}

/// Run one search, with smaller pages while GitHub times out.
fn fetch_search(name: &str, q: &str) -> Result<SearchPage, String> {
    let query = format!("query={QUERY}");
    let q = format!("q={q}");
    let mut last = String::new();
    for first in PAGE_SIZES {
        let first_arg = format!("first={first}");
        let args = ["api", "graphql", "-f", &query, "-f", &q, "-F", &first_arg];
        match run_gh_graphql(&args).and_then(|json| parse_search(&json)) {
            Ok(page) => return Ok(page),
            Err(e) if is_timeout(&e) => {
                log(&format!(
                    "Search '{name}' timed out with first={first}: {e}"
                ));
                last = e;
            }
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// PRs from one poll, plus warnings for PRs GitHub would not return.
///
/// The four searches run as separate requests, side by side. If any of them
/// fails the whole poll fails: a partial list would make the missing PRs look
/// removed and then new again, re-running hooks.
pub fn fetch_prs() -> Result<(Vec<PullRequest>, Vec<String>), String> {
    let login = viewer_login()?;
    let handles: Vec<_> = search_queries(&login)
        .into_iter()
        .map(|(name, q)| (name, std::thread::spawn(move || fetch_search(name, &q))))
        .collect();
    let mut searches = Vec::new();
    let mut errors = Vec::new();
    let mut failed = Vec::new();
    let mut rate_limit = None;
    for (name, handle) in handles {
        let page = handle
            .join()
            .unwrap_or_else(|_| Err("search thread panicked".to_string()));
        match page {
            Ok(page) => {
                errors.extend(page.errors);
                rate_limit = combine_rate(rate_limit, page.rate_limit);
                searches.push((name, page.result));
            }
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    if !failed.is_empty() {
        return Err(failed.join(" / "));
    }
    let fetched = merge(searches, &errors, rate_limit, &login);
    if let Some(rl) = &fetched.rate_limit {
        log(&format!(
            "GraphQL cost={} remaining={} reset={}",
            rl.cost, rl.remaining, rl.reset_at
        ));
    }
    for (name, total) in &fetched.truncated {
        log(&format!(
            "Search '{name}' matched {total} PRs; only the most recently updated page is shown"
        ));
    }
    for e in &fetched.partial_errors {
        log(e);
    }
    Ok((fetched.prs, fetched.partial_errors))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("fixture.json");

    fn parsed() -> Vec<PullRequest> {
        parse_response(FIXTURE, "me").unwrap().prs
    }

    fn find(prs: &[PullRequest], n: u64) -> &PullRequest {
        prs.iter().find(|p| p.number == n).unwrap()
    }

    #[test]
    fn merges_searches_without_duplicates() {
        let prs = parsed();
        let numbers: Vec<u64> = prs.iter().map(|p| p.number).collect();
        assert_eq!(numbers, vec![1, 2, 3, 4]);
    }

    #[test]
    fn decides_kind_and_flags() {
        let prs = parsed();
        let p1 = find(&prs, 1);
        assert_eq!(p1.kind, PrKind::Review);
        assert!(
            p1.review_requested && p1.assigned,
            "#1 is requested and assigned"
        );
        let p2 = find(&prs, 2);
        assert_eq!(p2.kind, PrKind::Review);
        assert!(!p2.review_requested, "#2 was only found as reviewed");
        assert_eq!(find(&prs, 3).kind, PrKind::Mine);
        assert_eq!(find(&prs, 4).kind, PrKind::Assignee);
        assert!(!find(&prs, 2).in_hook_scope());
        assert!(!find(&prs, 3).in_hook_scope());
        assert!(find(&prs, 4).in_hook_scope());
    }

    #[test]
    fn reads_auto_merge() {
        let prs = parsed();
        assert_eq!(find(&prs, 3).detail.auto_merge.as_deref(), Some("SQUASH"));
        assert_eq!(find(&prs, 1).detail.auto_merge, None);
    }

    #[test]
    fn reads_the_description() {
        let prs = parsed();
        let about = prs[0].detail.about.as_ref().unwrap();
        assert_eq!(about.body, "## 背景\n\n- 理由");
        assert_eq!(
            (about.base.as_str(), about.head.as_str()),
            ("main", "fix/login")
        );
        assert_eq!(
            (about.additions, about.deletions, about.changed_files),
            (12, 3, 1)
        );
        // A PR without a description is still one we know about.
        assert_eq!(prs[1].detail.about.as_ref().unwrap().body, "");
    }

    #[test]
    fn long_descriptions_are_cut_between_characters() {
        assert_eq!(cut_body("あ".repeat(MAX_BODY)), "あ".repeat(MAX_BODY));
        let cut = cut_body("あ".repeat(MAX_BODY + 1));
        assert!(cut.starts_with(&"あ".repeat(MAX_BODY)));
        assert!(cut.ends_with("（長いので途中まで）"));
    }

    #[test]
    fn reads_detail_fields() {
        let prs = parsed();
        let p3 = find(&prs, 3);
        assert_eq!(p3.detail.ci.as_deref(), Some("FAILURE"));
        assert_eq!(p3.detail.threads.len(), 1);
        assert_eq!(p3.detail.threads[0].last_author.as_deref(), Some("bob"));
        let p2 = find(&prs, 2);
        assert_eq!(p2.detail.reviews[0].commit.as_deref(), Some("aaa"));
        assert_eq!(find(&prs, 1).labels[0].name, "yolo");
        assert_eq!(
            find(&prs, 1).detail.files,
            vec!["apps/payments/src/main.ts"]
        );
    }

    #[test]
    fn assigns_statuses() {
        let prs = parsed();
        assert_eq!(find(&prs, 1).status, Some(Status::New));
        assert_eq!(find(&prs, 2).status, Some(Status::WaitingAuthor));
        assert_eq!(find(&prs, 3).status, Some(Status::CiFailed));
        assert_eq!(find(&prs, 4).status, None);
    }

    #[test]
    fn reports_truncated_searches_and_rate_limit() {
        let f = parse_response(FIXTURE, "me").unwrap();
        assert_eq!(f.truncated, vec![("reviewed", 120)]);
        assert_eq!(f.rate_limit.unwrap().cost, 3);
    }

    #[test]
    fn graphql_errors_are_returned() {
        let err =
            parse_response(r#"{"data":null,"errors":[{"message":"boom"}]}"#, "me").unwrap_err();
        assert!(err.contains("boom"), "{err}");
    }

    #[test]
    fn errors_next_to_data_become_warnings() {
        let json = r#"{
          "data": {
            "requested": {"issueCount": 2, "nodes": [null, {"number": 5, "title": "ok",
              "url": "u", "updatedAt": "2026-12-20T00:00:00Z", "author": {"login": "a"},
              "repository": {"nameWithOwner": "o/r"}}]},
            "reviewed": null,
            "mine": {"issueCount": 0, "nodes": []},
            "assigned": {"issueCount": 0, "nodes": []}
          },
          "errors": [
            {"message": "Resource protected by organization SAML enforcement."},
            {"message": "Resource protected by organization SAML enforcement."},
            {"message": "Something else"}
          ]
        }"#;
        let f = parse_response(json, "me").unwrap();
        assert_eq!(f.prs.len(), 1);
        assert_eq!(f.prs[0].number, 5);
        assert_eq!(f.partial_errors.len(), 2, "{:?}", f.partial_errors);
        assert!(f.partial_errors[0].contains("2 件"));
        assert!(f.partial_errors[0].contains("SSO"));
        assert!(has_data(json));
        assert!(!has_data(r#"{"data":null,"errors":[]}"#));
        assert!(!has_data("not json"));
    }

    #[test]
    fn single_search_responses_merge_like_the_combined_one() {
        let page = |n: u64, cost: u32| {
            format!(
                r#"{{"data":{{"rateLimit":{{"cost":{cost},"remaining":{},"resetAt":"r"}},
                "search":{{"issueCount":1,"nodes":[{{"number":{n},"title":"t","url":"u",
                "updatedAt":"2026-12-20T00:00:00Z","author":{{"login":"a"}},
                "repository":{{"nameWithOwner":"o/r"}}}}]}}}}}}"#,
                5000 - cost
            )
        };
        let requested = parse_search(&page(1, 1)).unwrap();
        let assigned = parse_search(&page(1, 2)).unwrap();
        let rate = combine_rate(requested.rate_limit, assigned.rate_limit).unwrap();
        assert_eq!((rate.cost, rate.remaining), (3, 4998));
        let f = merge(
            vec![
                ("requested", requested.result),
                ("reviewed", None),
                (
                    "mine",
                    parse_search(r#"{"data":{"search":null}}"#).unwrap().result,
                ),
                ("assigned", assigned.result),
            ],
            &[],
            None,
            "me",
        );
        assert_eq!(f.prs.len(), 1);
        assert!(f.prs[0].review_requested && f.prs[0].assigned);
        assert!(
            parse_search(r#"{"data":null,"errors":[{"message":"boom"}]}"#)
                .unwrap_err()
                .contains("boom")
        );
    }

    #[test]
    fn timeouts_are_recognized() {
        assert!(is_timeout("gh command failed: gh: HTTP 502"));
        assert!(is_timeout("GraphQL error: Something went wrong while executing your query. This may be the result of a timeout"));
        assert!(!is_timeout(
            "gh command failed: gh: HTTP 401: Bad credentials"
        ));
    }

    #[test]
    fn search_queries_use_login() {
        let q = search_queries("me");
        assert!(q[0].1.contains("review-requested:me"));
        assert!(q[1].1.contains("reviewed-by:me -author:me"));
        assert!(q[2].1.contains("author:me"));
        assert!(q[3].1.contains("assignee:me"));
    }
}
