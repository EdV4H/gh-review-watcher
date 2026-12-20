//! Pure bookkeeping for one polling loop: given the PRs a poll returned, decide
//! which hooks to run. Kept free of I/O (apart from the debug log) so it can be
//! tested without `gh` or a terminal.

use crate::config::Config;
use crate::github::PullRequest;
use crate::log::log;
use std::collections::{HashMap, HashSet};

/// Identifies a PR across polls: `(owner/repo, number)`.
pub type PrKey = (String, u64);

fn key_of(pr: &PullRequest) -> PrKey {
    (pr.repo().to_string(), pr.number)
}

/// One hook invocation: the command template and the PR it is expanded for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRun {
    pub pr: PullRequest,
    pub command: String,
}

/// Hooks a poll asks for, grouped by hook type, in the order they should run.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HookPlan {
    pub on_new_pr: Vec<HookRun>,
    pub on_remove: Vec<HookRun>,
    pub on_poll: Vec<HookRun>,
}

impl HookPlan {
    pub fn is_empty(&self) -> bool {
        self.on_new_pr.is_empty() && self.on_remove.is_empty() && self.on_poll.is_empty()
    }
}

/// State carried from one poll to the next.
#[derive(Debug)]
pub struct WatchState {
    known_prs: HashMap<PrKey, PullRequest>,
    /// `(repo, number, hook name)` of `on_poll` hooks that already ran, so each
    /// runs at most once per PR.
    executed_poll: HashSet<(String, u64, String)>,
    first_run: bool,
}

impl Default for WatchState {
    fn default() -> Self {
        Self::new()
    }
}

impl WatchState {
    pub fn new() -> Self {
        Self {
            known_prs: HashMap::new(),
            executed_poll: HashSet::new(),
            first_run: true,
        }
    }

    /// Record the result of a successful poll and return the hooks to run.
    ///
    /// The first poll only seeds the known set and runs nothing, so PRs that
    /// were already open when the app started do not fire `on_new_pr`.
    ///
    /// Only PRs in the hook scope ([`PullRequest::in_hook_scope`]: review
    /// requests and assigned PRs) count here, so the viewer's own PRs and PRs
    /// already reviewed never fire these hooks.
    pub fn observe(&mut self, all_prs: &[PullRequest], config: &Config) -> HookPlan {
        let mut plan = HookPlan::default();
        let scoped: Vec<PullRequest> = all_prs
            .iter()
            .filter(|pr| pr.in_hook_scope())
            .cloned()
            .collect();
        let prs: &[PullRequest] = &scoped;

        if self.first_run {
            log(&format!(
                "First run: {} PRs loaded into known set",
                prs.len()
            ));
            self.known_prs = prs.iter().map(|pr| (key_of(pr), pr.clone())).collect();
            self.first_run = false;
            return plan;
        }

        let current_ids: HashSet<PrKey> = prs.iter().map(key_of).collect();

        let new_prs: Vec<&PullRequest> = prs
            .iter()
            .filter(|pr| !self.known_prs.contains_key(&key_of(pr)))
            .collect();

        log(&format!(
            "Poll: {} PRs total, {} new",
            prs.len(),
            new_prs.len()
        ));

        if !new_prs.is_empty() {
            let review_new: Vec<&PullRequest> = new_prs
                .into_iter()
                .filter(|pr| pr.review_requested)
                .collect();
            if review_new.is_empty() {
                log("Skipping hooks: no new PR has a review request");
            } else {
                log(&format!(
                    "Running {} hooks for {} new PRs",
                    config.on_new_pr.len(),
                    review_new.len()
                ));
                for pr in review_new {
                    for act in &config.on_new_pr {
                        plan.on_new_pr.push(HookRun {
                            pr: pr.clone(),
                            command: act.command.clone(),
                        });
                    }
                }
            }
        }

        // Only update known_prs when the API returns results. An empty response
        // likely means a transient API failure, and resetting known_prs would
        // cause all PRs to be re-detected as "new" on the next successful poll.
        // The check uses the whole list: when it has the viewer's own or
        // reviewed PRs, the API answered and an empty scope is real.
        if !all_prs.is_empty() {
            if !config.on_remove.is_empty() {
                let removed: Vec<&PullRequest> = self
                    .known_prs
                    .iter()
                    .filter(|(key, _)| !current_ids.contains(*key))
                    .map(|(_, pr)| pr)
                    .collect();
                if !removed.is_empty() {
                    log(&format!(
                        "Running {} on_remove hooks for {} removed PRs",
                        config.on_remove.len(),
                        removed.len()
                    ));
                    for pr in removed {
                        for act in &config.on_remove {
                            plan.on_remove.push(HookRun {
                                pr: pr.clone(),
                                command: act.command.clone(),
                            });
                        }
                    }
                }
            }
            self.known_prs = prs.iter().map(|pr| (key_of(pr), pr.clone())).collect();
        } else {
            log("Skipping known_prs update: empty API response");
        }

        // on_poll: every requested PR, once per PR per hook.
        if !config.on_poll.is_empty() {
            let review_prs: Vec<&PullRequest> =
                prs.iter().filter(|pr| pr.review_requested).collect();
            for pr in &review_prs {
                for act in &config.on_poll {
                    let key = (pr.repo().to_string(), pr.number, act.name.clone());
                    if self.executed_poll.insert(key) {
                        plan.on_poll.push(HookRun {
                            pr: (*pr).clone(),
                            command: act.command.clone(),
                        });
                    }
                }
            }
            // Forget PRs that are no longer listed.
            self.executed_poll.retain(|(repo, num, _)| {
                review_prs
                    .iter()
                    .any(|pr| pr.repo() == repo && pr.number == *num)
            });
            if !plan.on_poll.is_empty() {
                log(&format!(
                    "Running on_poll hooks for {} PR-hook pairs",
                    plan.on_poll.len()
                ));
            }
        }

        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ActionCommand;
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
}
