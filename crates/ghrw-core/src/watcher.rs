use crate::action;
use crate::config::Config;
use crate::github::{self, PullRequest};
use crate::log::log;
use crate::poll::{HookRun, StatusChange, WatchState};
use crate::rules::{self, RulesFileWatch};
use crate::status;
use crate::store::{self, AutoAction, Store};
use crate::verdict;
use chrono::Local;
use std::path::Path;
use tokio::sync::mpsc;
use tokio::time::{self, Duration};

/// What a successful poll reports to frontends.
#[derive(Debug, Default)]
pub struct Snapshot {
    pub prs: Vec<PullRequest>,
    /// Notices to show: a broken `rules.toml`, rules past their `review_by`.
    pub warnings: Vec<String>,
    /// Recent things automation did on its own, newest first.
    pub auto_actions: Vec<AutoAction>,
    /// What this poll found: PRs newly requested/assigned, PRs that left that
    /// set, and status changes. Empty on the first poll.
    pub new_prs: Vec<PullRequest>,
    pub removed: Vec<PullRequest>,
    pub changes: Vec<StatusChange>,
}

pub enum WatcherEvent {
    Updated(Snapshot),
    Error(String),
}

/// Fetch, then apply rules and verdicts and decide final statuses.
pub fn poll_once(
    rules: &rules::Rules,
    reviews_dir: &Path,
) -> Result<(Vec<PullRequest>, Vec<String>), String> {
    let (mut prs, partial_errors) = github::fetch_prs()?;
    let login = github::viewer_login()?;
    rules.apply(&mut prs, Local::now().date_naive());
    for pr in &mut prs {
        if pr.kind == github::PrKind::Review {
            pr.verdict = verdict::load(reviews_dir, pr);
        }
        pr.status = status::classify(pr, &login);
    }
    Ok((prs, partial_errors))
}

/// Seconds between the two polls after an action: GitHub's search can lag
/// a few seconds behind a review that was just submitted.
pub const REFRESH_AGAIN_AFTER_ACTION_SECS: u64 = 10;

/// For [`action::run_command_then`]: poll as soon as a manual action has
/// finished, and once more a little later.
pub fn refresh_after_action(refresh: mpsc::UnboundedSender<()>) -> impl FnOnce() + Send + 'static {
    move || {
        let _ = refresh.send(());
        std::thread::sleep(std::time::Duration::from_secs(
            REFRESH_AGAIN_AFTER_ACTION_SECS,
        ));
        let _ = refresh.send(());
    }
}

/// Run a group of hooks on a background thread, in order, without blocking polling.
fn run_hooks(runs: Vec<HookRun>) {
    if runs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for run in &runs {
            action::run_hook(run);
        }
    });
}

/// Open the state database and load the last saved state. Without a usable
/// database the watcher still runs, but forgets its state on exit.
fn open_store() -> (Option<Store>, WatchState) {
    let path = store::default_path();
    match Store::open(&path).and_then(|s| s.load().map(|st| (s, st))) {
        Ok((store, state)) => {
            log(&format!(
                "State loaded from {}: {} PRs, seeded={}",
                path.display(),
                state.prs.len(),
                state.seeded
            ));
            (Some(store), state)
        }
        Err(e) => {
            log(&format!(
                "State database unavailable, running in memory: {e}"
            ));
            (None, WatchState::new())
        }
    }
}

/// Start polling. Send `()` on the returned channel to poll right away.
pub fn spawn_watcher(
    config: Config,
    tx: mpsc::UnboundedSender<WatcherEvent>,
) -> mpsc::UnboundedSender<()> {
    let (refresh_tx, mut refresh_rx) = mpsc::unbounded_channel::<()>();
    tokio::spawn(async move {
        let (mut store, mut state) = open_store();
        let mut rules_watch = RulesFileWatch::new(rules::rules_path());
        let reviews_dir = verdict::reviews_dir();

        loop {
            let mut warnings = Vec::new();
            if let Err(e) = rules_watch.refresh() {
                warnings.push(format!(
                    "rules.toml を読み直せませんでした（前のルールのまま）: {e}"
                ));
            }
            warnings.extend(crate::tools::missing_tool_warnings(
                &config,
                &std::env::var("PATH").unwrap_or_default(),
            ));
            let expired = rules_watch.rules.expired(Local::now().date_naive());
            if !expired.is_empty() {
                warnings.push(format!("見直し日を過ぎたルール: {}", expired.join(", ")));
            }
            // `gh` blocks; let the runtime move other tasks off this thread.
            let fetched =
                tokio::task::block_in_place(|| poll_once(&rules_watch.rules, &reviews_dir));
            match fetched {
                Ok((prs, partial_errors)) => {
                    log(&format!(
                        "Polled {} PRs ({} partial errors)",
                        prs.len(),
                        partial_errors.len()
                    ));
                    warnings.extend(partial_errors);
                    let plan = state.observe(&prs, &config);
                    if let Some(store) = store.as_mut() {
                        if let Err(e) = store.save(&state) {
                            log(&format!("Failed to save state: {e}"));
                        }
                    }
                    run_hooks(plan.on_new_pr);
                    run_hooks(plan.on_remove);
                    run_hooks(plan.on_status_change);
                    run_hooks(plan.on_poll);
                    let auto_actions = store
                        .as_ref()
                        .and_then(|s| s.recent_actions(200).ok())
                        .unwrap_or_default();
                    let _ = tx.send(WatcherEvent::Updated(Snapshot {
                        prs,
                        warnings,
                        auto_actions,
                        new_prs: state.last_new.clone(),
                        removed: state.last_removed.clone(),
                        changes: state.last_changes.clone(),
                    }));
                }
                Err(e) => {
                    log(&format!("Poll failed: {e}"));
                    let _ = tx.send(WatcherEvent::Error(e));
                }
            }

            tokio::select! {
                _ = time::sleep(Duration::from_secs(config.interval)) => {}
                Some(()) = refresh_rx.recv() => {
                    // Collapse several presses into one poll.
                    while refresh_rx.try_recv().is_ok() {}
                }
            }
        }
    });
    refresh_tx
}
