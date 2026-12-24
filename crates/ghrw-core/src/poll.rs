//! Pure bookkeeping for one polling loop: given the PRs a poll returned, decide
//! which hooks to run. Kept free of I/O (apart from the debug log) so it can be
//! tested without `gh` or a terminal. [`crate::store`] saves and restores the
//! state between runs.

use crate::config::{ActionCommand, Config};
use crate::github::PullRequest;
use crate::log::log;
use crate::status::Status;
use crate::verdict::VerdictState;
use std::collections::{HashMap, HashSet};

/// Identifies a PR across polls: `(owner/repo, number)`.
pub type PrKey = (String, u64);

pub fn key_of(pr: &PullRequest) -> PrKey {
    (pr.repo().to_string(), pr.number)
}

/// One hook invocation: the command template and the PR it is expanded for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRun {
    pub pr: PullRequest,
    pub command: String,
    /// The status before the change, for `on_status_change` (`{prev_status}`).
    pub prev_status: Option<Status>,
}

/// Hooks a poll asks for, grouped by hook type, in the order they should run.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HookPlan {
    pub on_new_pr: Vec<HookRun>,
    pub on_remove: Vec<HookRun>,
    pub on_status_change: Vec<HookRun>,
    pub on_poll: Vec<HookRun>,
}

impl HookPlan {
    pub fn is_empty(&self) -> bool {
        self.on_new_pr.is_empty()
            && self.on_remove.is_empty()
            && self.on_status_change.is_empty()
            && self.on_poll.is_empty()
    }
}

/// A status change seen by one poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusChange {
    pub pr: PullRequest,
    pub from: Option<Status>,
    pub to: Option<Status>,
}

/// State carried from one poll to the next.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WatchState {
    /// Every PR the last successful poll returned, in or out of hook scope.
    pub prs: HashMap<PrKey, PullRequest>,
    /// `(repo, number, hook name)` of `on_poll` hooks that already ran, so each
    /// runs at most once per PR.
    pub executed_poll: HashSet<(String, u64, String)>,
    /// Set once a poll has been recorded. Until then the first poll only seeds
    /// the state, so a fresh install does not fire hooks for every open PR.
    pub seeded: bool,
    /// Status changes found by the last [`observe`](Self::observe), for the
    /// store's history and for frontends.
    pub last_changes: Vec<StatusChange>,
    /// PRs the last poll found newly in the hook scope, and ones that left it.
    pub last_new: Vec<PullRequest>,
    pub last_removed: Vec<PullRequest>,
    /// The head automation was last asked to handle, per PR. Not saved.
    auto_asked: HashMap<PrKey, String>,
}

fn run(pr: &PullRequest, act: &ActionCommand, prev_status: Option<Status>) -> Option<HookRun> {
    act.matches(pr, prev_status).then(|| HookRun {
        pr: pr.clone(),
        command: act.command.clone(),
        prev_status,
    })
}

impl WatchState {
    pub fn new() -> Self {
        Self::default()
    }

    fn was_in_scope(&self, key: &PrKey) -> bool {
        self.prs.get(key).is_some_and(|p| p.in_hook_scope())
    }

    /// Automation is due on `pr`'s head, but no status change says so.
    ///
    /// A poll does not see everything: the author can push again before one
    /// sees the last review (auto, then auto), and a PR can drop off the
    /// searches' first page and come back with new commits. Without this
    /// such a PR stays "auto" with nobody looking at it.
    fn auto_is_due(&self, pr: &PullRequest) -> bool {
        if pr.status != Some(Status::Auto) {
            return false;
        }
        let head = &pr.detail.head_sha;
        let done = pr
            .verdict
            .as_ref()
            .is_some_and(|v| v.state == VerdictState::Done && v.is_for(head));
        if done || head.is_empty() {
            return false;
        }
        let key = key_of(pr);
        if let Some(asked) = self.auto_asked.get(&key) {
            return asked != head;
        }
        match self.prs.get(&key) {
            // Back on the list. A new request goes to `on_new_pr`.
            None => !pr.review_requested,
            // After a restart: the head moved while nobody watched, or the
            // verdict left is for an older one.
            Some(prev) => prev.detail.head_sha != *head || pr.verdict.is_some(),
        }
    }

    fn note_auto(&mut self, prs: &[PullRequest]) {
        for pr in prs.iter().filter(|p| p.status == Some(Status::Auto)) {
            self.auto_asked
                .insert(key_of(pr), pr.detail.head_sha.clone());
        }
    }

    /// Record the result of a successful poll and return the hooks to run.
    ///
    /// `on_new_pr`, `on_remove` and `on_poll` only look at PRs in the hook
    /// scope ([`PullRequest::in_hook_scope`]: review requests and assigned
    /// PRs), so the viewer's own PRs and PRs already reviewed never fire them.
    /// `on_status_change` looks at every PR.
    ///
    /// An empty poll is treated as a transient API failure and changes
    /// nothing: resetting the state would make every PR look new next time.
    pub fn observe(&mut self, all_prs: &[PullRequest], config: &Config) -> HookPlan {
        let mut plan = HookPlan::default();
        self.last_changes.clear();
        self.last_new.clear();
        self.last_removed.clear();

        if all_prs.is_empty() {
            log("Skipping state update: empty API response");
            return plan;
        }

        let current: HashMap<PrKey, PullRequest> =
            all_prs.iter().map(|pr| (key_of(pr), pr.clone())).collect();

        if !self.seeded {
            log(&format!(
                "First run: {} PRs loaded into known set",
                all_prs.len()
            ));
            self.prs = current;
            self.seeded = true;
            self.note_auto(all_prs);
            return plan;
        }

        // on_new_pr: requested PRs that were not in scope last time.
        let new_prs: Vec<&PullRequest> = all_prs
            .iter()
            .filter(|pr| pr.in_hook_scope() && !self.was_in_scope(&key_of(pr)))
            .collect();
        log(&format!(
            "Poll: {} PRs total, {} new in hook scope",
            all_prs.len(),
            new_prs.len()
        ));
        self.last_new = new_prs.iter().map(|pr| (*pr).clone()).collect();
        for pr in new_prs.iter().filter(|pr| pr.review_requested) {
            for act in &config.on_new_pr {
                plan.on_new_pr.extend(run(pr, act, None));
            }
        }

        // on_remove: PRs that were in scope and no longer are.
        let mut removed: Vec<&PullRequest> = self
            .prs
            .iter()
            .filter(|(key, prev)| {
                prev.in_hook_scope() && !current.get(*key).is_some_and(|p| p.in_hook_scope())
            })
            .map(|(_, prev)| prev)
            .collect();
        removed.sort_by_key(|pr| key_of(pr));
        let removed_owned: Vec<PullRequest> = removed.iter().map(|pr| (*pr).clone()).collect();
        for pr in removed {
            for act in &config.on_remove {
                plan.on_remove.extend(run(pr, act, pr.status));
            }
        }

        // on_status_change: PRs seen last time whose status differs now.
        for pr in all_prs {
            let Some(prev) = self.prs.get(&key_of(pr)) else {
                continue;
            };
            if prev.status == pr.status {
                continue;
            }
            log(&format!(
                "Status change {}#{}: {:?} -> {:?}",
                pr.repo(),
                pr.number,
                prev.status,
                pr.status
            ));
            self.last_changes.push(StatusChange {
                pr: pr.clone(),
                from: prev.status,
                to: pr.status,
            });
            for act in &config.on_status_change {
                plan.on_status_change.extend(run(pr, act, prev.status));
            }
        }

        // Hooks waiting for "auto" also run for a new head that automation
        // still owes a review. Not a status change, so nothing else fires.
        let asked: HashSet<PrKey> = self
            .last_changes
            .iter()
            .map(|c| &c.pr)
            .chain(self.last_new.iter().filter(|p| p.review_requested))
            .map(key_of)
            .collect();
        for pr in all_prs {
            if asked.contains(&key_of(pr)) || !self.auto_is_due(pr) {
                continue;
            }
            log(&format!(
                "Automation is due on {}#{} ({})",
                pr.repo(),
                pr.number,
                pr.detail.head_sha
            ));
            for act in &config.on_status_change {
                if act.when.as_ref().is_some_and(|w| w.wants_auto()) {
                    plan.on_status_change
                        .extend(run(pr, act, Some(Status::Auto)));
                }
            }
        }
        self.note_auto(all_prs);

        // on_poll: every requested PR, once per PR per hook.
        let requested: Vec<&PullRequest> =
            all_prs.iter().filter(|pr| pr.review_requested).collect();
        for pr in &requested {
            for act in &config.on_poll {
                let key = (pr.repo().to_string(), pr.number, act.name.clone());
                if self.executed_poll.contains(&key) {
                    continue;
                }
                if let Some(r) = run(pr, act, None) {
                    self.executed_poll.insert(key);
                    plan.on_poll.push(r);
                }
            }
        }
        // Forget PRs that are no longer requested, so a hook runs again if
        // the PR comes back.
        self.executed_poll.retain(|(repo, num, _)| {
            requested
                .iter()
                .any(|pr| pr.repo() == repo && pr.number == *num)
        });

        if !plan.is_empty() {
            log(&format!(
                "Hooks: {} on_new_pr, {} on_remove, {} on_status_change, {} on_poll",
                plan.on_new_pr.len(),
                plan.on_remove.len(),
                plan.on_status_change.len(),
                plan.on_poll.len()
            ));
        }

        self.last_removed = removed_owned;
        self.prs = current;
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::When;
    use crate::github::{AuthorInfo, PrKind, RepoInfo};

    /// `Review` stands for a requested PR, `Assignee` for an assigned one and
    /// `Mine` for the viewer's own PR (outside the hook scope).
    fn pr(repo: &str, number: u64, kind: PrKind) -> PullRequest {
        PullRequest {
            repository: RepoInfo {
                name_with_owner: repo.to_string(),
            },
            number,
            title: format!("PR {number}"),
            author: AuthorInfo {
                login: "someone".to_string(),
            },
            updated_at: "2026-12-20T00:00:00Z".to_string(),
            url: format!("https://github.com/{repo}/pull/{number}"),
            kind,
            review_requested: kind == PrKind::Review,
            assigned: kind == PrKind::Assignee,
            ..PullRequest::default()
        }
    }

    fn hook(name: &str) -> ActionCommand {
        ActionCommand {
            name: name.to_string(),
            command: format!("echo {name} {{number}}"),
            when: None,
            recommend: Vec::new(),
        }
    }

    fn config(new: &[&str], remove: &[&str], poll: &[&str]) -> Config {
        Config {
            on_new_pr: new.iter().map(|n| hook(n)).collect(),
            on_remove: remove.iter().map(|n| hook(n)).collect(),
            on_poll: poll.iter().map(|n| hook(n)).collect(),
            ..Config::default()
        }
    }

    fn numbers(runs: &[HookRun]) -> Vec<u64> {
        runs.iter().map(|r| r.pr.number).collect()
    }

    #[test]
    fn first_poll_runs_nothing() {
        let cfg = config(&["new"], &["rm"], &["poll"]);
        let mut st = WatchState::new();
        let plan = st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        assert!(plan.is_empty());
    }

    #[test]
    fn new_review_pr_fires_on_new_pr_for_each_hook() {
        let cfg = config(&["a", "b"], &[], &[]);
        let mut st = WatchState::new();
        st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        let plan = st.observe(
            &[pr("o/r", 1, PrKind::Review), pr("o/r", 2, PrKind::Review)],
            &cfg,
        );
        assert_eq!(numbers(&plan.on_new_pr), vec![2, 2]);
        assert_eq!(plan.on_new_pr[0].command, "echo a {number}");
        assert_eq!(plan.on_new_pr[1].command, "echo b {number}");
    }

    #[test]
    fn new_assignee_pr_does_not_fire_on_new_pr() {
        let cfg = config(&["a"], &[], &[]);
        let mut st = WatchState::new();
        st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        let plan = st.observe(
            &[pr("o/r", 1, PrKind::Review), pr("o/r", 2, PrKind::Assignee)],
            &cfg,
        );
        assert!(plan.on_new_pr.is_empty());
    }

    #[test]
    fn removed_pr_fires_on_remove() {
        let cfg = config(&[], &["rm"], &[]);
        let mut st = WatchState::new();
        st.observe(
            &[pr("o/r", 1, PrKind::Review), pr("o/r", 2, PrKind::Review)],
            &cfg,
        );
        let plan = st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        assert_eq!(numbers(&plan.on_remove), vec![2]);
    }

    #[test]
    fn empty_response_keeps_known_set() {
        let cfg = config(&["new"], &["rm"], &[]);
        let mut st = WatchState::new();
        st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        let plan = st.observe(&[], &cfg);
        assert!(
            plan.on_remove.is_empty(),
            "an empty poll must not look like a removal"
        );
        let plan = st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        assert!(
            plan.on_new_pr.is_empty(),
            "PR #1 must not be re-detected as new"
        );
    }

    #[test]
    fn on_poll_runs_once_per_pr_and_hook() {
        let cfg = config(&[], &[], &["p"]);
        let mut st = WatchState::new();
        let prs = [pr("o/r", 1, PrKind::Review), pr("o/r", 2, PrKind::Assignee)];
        st.observe(&prs, &cfg);
        let plan = st.observe(&prs, &cfg);
        assert_eq!(numbers(&plan.on_poll), vec![1], "assignee PRs are skipped");
        let plan = st.observe(&prs, &cfg);
        assert!(plan.on_poll.is_empty(), "already ran for #1");
    }

    #[test]
    fn on_poll_reruns_after_pr_leaves_and_returns() {
        let cfg = config(&[], &[], &["p"]);
        let mut st = WatchState::new();
        let one = [pr("o/r", 1, PrKind::Review)];
        let two = [pr("o/r", 2, PrKind::Review)];
        st.observe(&one, &cfg);
        assert_eq!(numbers(&st.observe(&one, &cfg).on_poll), vec![1]);
        st.observe(&two, &cfg);
        assert_eq!(numbers(&st.observe(&one, &cfg).on_poll), vec![1]);
    }

    #[test]
    fn prs_outside_hook_scope_never_fire_hooks() {
        let cfg = config(&["new"], &["rm"], &["p"]);
        let mut st = WatchState::new();
        let mut reviewed = pr("o/r", 3, PrKind::Review);
        reviewed.review_requested = false;
        st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        let all = [
            pr("o/r", 1, PrKind::Review),
            pr("o/r", 2, PrKind::Mine),
            reviewed.clone(),
        ];
        let plan = st.observe(&all, &cfg);
        assert!(
            plan.on_new_pr.is_empty(),
            "own and reviewed PRs are not new requests"
        );
        assert_eq!(numbers(&plan.on_poll), vec![1]);
        // #1's request is fulfilled: it stays in the list as reviewed, which
        // fires on_remove just like the original watcher.
        let mut done = pr("o/r", 1, PrKind::Review);
        done.review_requested = false;
        let plan = st.observe(&[done, pr("o/r", 2, PrKind::Mine), reviewed], &cfg);
        assert_eq!(numbers(&plan.on_remove), vec![1]);
    }

    fn with_status(mut p: PullRequest, st: Status) -> PullRequest {
        p.status = Some(st);
        p
    }

    #[test]
    fn status_change_fires_for_any_kind_with_prev_status() {
        let cfg = Config {
            on_status_change: vec![hook("chg")],
            ..Config::default()
        };
        let mut st = WatchState::new();
        let mine = pr("o/r", 2, PrKind::Mine);
        st.observe(
            &[
                with_status(pr("o/r", 1, PrKind::Review), Status::New),
                with_status(mine.clone(), Status::WaitingReview),
            ],
            &cfg,
        );
        let plan = st.observe(
            &[
                with_status(pr("o/r", 1, PrKind::Review), Status::New),
                with_status(mine, Status::CiFailed),
            ],
            &cfg,
        );
        assert_eq!(numbers(&plan.on_status_change), vec![2]);
        assert_eq!(
            plan.on_status_change[0].prev_status,
            Some(Status::WaitingReview)
        );
        assert_eq!(st.last_changes.len(), 1);
        assert_eq!(st.last_changes[0].to, Some(Status::CiFailed));
    }

    /// `to = "auto"` like the bundled auto-rereview, and a hook without it.
    fn auto_config() -> Config {
        let mut rereview = hook("rereview");
        rereview.when = Some(When {
            status: vec!["auto".into()],
            ..When::default()
        });
        Config {
            on_new_pr: vec![hook("new")],
            on_status_change: vec![rereview, hook("notify")],
            ..Config::default()
        }
    }

    fn auto_pr(number: u64, head: &str, reviewed: Option<&str>) -> PullRequest {
        let mut p = with_status(pr("o/r", number, PrKind::Review), Status::Auto);
        p.review_requested = false;
        p.detail.head_sha = head.into();
        p.verdict = reviewed.map(|sha| crate::verdict::Verdict {
            state: VerdictState::Done,
            reviewed_sha: sha.into(),
            ..Default::default()
        });
        p
    }

    fn commands(plan: &HookPlan) -> Vec<&str> {
        plan.on_status_change
            .iter()
            .map(|r| r.command.as_str())
            .collect()
    }

    #[test]
    fn a_push_while_still_auto_asks_automation_again() {
        let cfg = auto_config();
        let mut st = WatchState::new();
        st.observe(&[auto_pr(1, "a", None)], &cfg);
        assert!(st.observe(&[auto_pr(1, "a", None)], &cfg).is_empty());
        // Reviewed "a" and pushed "b" between two polls.
        let plan = st.observe(&[auto_pr(1, "b", Some("a"))], &cfg);
        assert_eq!(commands(&plan), vec!["echo rereview {number}"]);
        assert!(st.last_changes.is_empty(), "no notification either");
        // Once per head, also while the review runs or after it failed.
        let plan = st.observe(&[auto_pr(1, "b", Some("a"))], &cfg);
        assert!(plan.is_empty());
    }

    #[test]
    fn a_pr_back_on_the_list_with_new_commits_is_due() {
        let cfg = auto_config();
        let other = pr("o/r", 9, PrKind::Review);
        let mut st = WatchState::new();
        st.observe(std::slice::from_ref(&other), &cfg);
        let plan = st.observe(&[other.clone(), auto_pr(1, "b", Some("a"))], &cfg);
        assert_eq!(commands(&plan), vec!["echo rereview {number}"]);
        // Requested again: that is on_new_pr's, and it must not run twice.
        let mut requested = auto_pr(2, "b", Some("a"));
        requested.review_requested = true;
        let plan = st.observe(&[other, auto_pr(1, "b", Some("a")), requested], &cfg);
        assert_eq!(numbers(&plan.on_new_pr), vec![2]);
        assert!(plan.on_status_change.is_empty());
    }

    #[test]
    fn a_restart_picks_up_what_was_left_behind() {
        let cfg = auto_config();
        // As loaded from the store: heads and statuses, no verdicts.
        let restarted = || {
            let mut st = WatchState::new();
            st.observe(&[auto_pr(1, "b", None)], &cfg);
            st.auto_asked.clear();
            st
        };
        let plan = restarted().observe(&[auto_pr(1, "b", Some("a"))], &cfg);
        assert_eq!(commands(&plan), vec!["echo rereview {number}"]);
        let plan = restarted().observe(&[auto_pr(1, "c", None)], &cfg);
        assert_eq!(commands(&plan), vec!["echo rereview {number}"]);
        // Already reviewed, or never touched by automation: left alone.
        assert!(restarted()
            .observe(&[auto_pr(1, "b", Some("b"))], &cfg)
            .is_empty());
        assert!(restarted()
            .observe(&[auto_pr(1, "b", None)], &cfg)
            .is_empty());
    }

    #[test]
    fn a_change_to_auto_runs_the_hook_once() {
        let cfg = auto_config();
        let mut st = WatchState::new();
        let mut before = auto_pr(1, "a", Some("a"));
        before.status = Some(Status::Approved);
        st.observe(&[before], &cfg);
        let plan = st.observe(&[auto_pr(1, "b", Some("a"))], &cfg);
        assert_eq!(
            commands(&plan),
            vec!["echo rereview {number}", "echo notify {number}"]
        );
    }

    #[test]
    fn new_pr_has_no_status_change() {
        let cfg = Config {
            on_status_change: vec![hook("chg")],
            ..Config::default()
        };
        let mut st = WatchState::new();
        st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        let plan = st.observe(
            &[
                pr("o/r", 1, PrKind::Review),
                with_status(pr("o/r", 2, PrKind::Review), Status::New),
            ],
            &cfg,
        );
        assert!(plan.on_status_change.is_empty());
    }

    #[test]
    fn when_filter_applies_to_hooks() {
        let mut only_mine_ci = hook("ci");
        only_mine_ci.when = Some(When {
            kind: vec!["mine".into()],
            status: vec!["ci_failed".into()],
            ..When::default()
        });
        let cfg = Config {
            on_status_change: vec![only_mine_ci],
            ..Config::default()
        };
        let mut st = WatchState::new();
        let a = pr("o/r", 1, PrKind::Mine);
        let b = pr("o/r", 2, PrKind::Mine);
        st.observe(
            &[
                with_status(a.clone(), Status::WaitingReview),
                with_status(b.clone(), Status::WaitingReview),
            ],
            &cfg,
        );
        let plan = st.observe(
            &[
                with_status(a, Status::CiFailed),
                with_status(b, Status::Ready),
            ],
            &cfg,
        );
        assert_eq!(numbers(&plan.on_status_change), vec![1]);
        assert_eq!(st.last_changes.len(), 2, "history keeps every change");
    }

    #[test]
    fn on_poll_skipped_by_when_runs_once_it_matches() {
        let mut yolo = hook("yolo");
        yolo.when = Some(When {
            status: vec!["rereview".into()],
            ..When::default()
        });
        let cfg = Config {
            on_poll: vec![yolo],
            ..Config::default()
        };
        let mut st = WatchState::new();
        let p = pr("o/r", 1, PrKind::Review);
        st.observe(&[with_status(p.clone(), Status::New)], &cfg);
        assert!(st
            .observe(&[with_status(p.clone(), Status::New)], &cfg)
            .on_poll
            .is_empty());
        let plan = st.observe(&[with_status(p.clone(), Status::Rereview)], &cfg);
        assert_eq!(numbers(&plan.on_poll), vec![1]);
        assert!(st
            .observe(&[with_status(p, Status::Rereview)], &cfg)
            .on_poll
            .is_empty());
    }

    #[test]
    fn restored_state_catches_prs_that_arrived_while_stopped() {
        let cfg = config(&["new"], &["rm"], &[]);
        let mut st = WatchState::new();
        st.observe(&[pr("o/r", 1, PrKind::Review)], &cfg);
        // Simulate a restart: a fresh process with the saved state.
        let mut restarted = st.clone();
        let plan = restarted.observe(&[pr("o/r", 2, PrKind::Review)], &cfg);
        assert_eq!(numbers(&plan.on_new_pr), vec![2]);
        assert_eq!(numbers(&plan.on_remove), vec![1]);
    }
}
