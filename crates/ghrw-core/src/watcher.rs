use crate::action;
use crate::config::Config;
use crate::github::{self, PullRequest};
use crate::poll::{HookRun, WatchState};
use tokio::sync::mpsc;
use tokio::time::{self, Duration};

pub enum WatcherEvent {
    Updated(Vec<PullRequest>),
    Error(String),
}

/// Run a group of hooks on a background thread, in order, without blocking polling.
fn run_hooks(runs: Vec<HookRun>) {
    if runs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for run in &runs {
            action::run_command(&run.command, &run.pr);
        }
    });
}

pub fn spawn_watcher(config: Config, tx: mpsc::UnboundedSender<WatcherEvent>) {
    tokio::spawn(async move {
        let mut state = WatchState::new();

        loop {
            match tokio::task::spawn_blocking(github::fetch_review_requests).await {
                Ok(Ok(prs)) => {
                    let plan = state.observe(&prs, &config);
                    run_hooks(plan.on_new_pr);
                    run_hooks(plan.on_remove);
                    run_hooks(plan.on_poll);
                    let _ = tx.send(WatcherEvent::Updated(prs));
                }
                Ok(Err(e)) => {
                    let _ = tx.send(WatcherEvent::Error(e));
                }
                Err(e) => {
                    let _ = tx.send(WatcherEvent::Error(format!("Task join error: {e}")));
                }
            }

            time::sleep(Duration::from_secs(config.interval)).await;
        }
    });
}
