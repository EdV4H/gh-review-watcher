use crate::action;
use crate::config::Config;
use crate::github::{self, PullRequest};
use crate::log::log;
use crate::poll::{HookRun, WatchState};
use crate::store::{self, Store};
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

pub fn spawn_watcher(config: Config, tx: mpsc::UnboundedSender<WatcherEvent>) {
    tokio::spawn(async move {
        let (mut store, mut state) = open_store();

        loop {
            match tokio::task::spawn_blocking(github::fetch_prs).await {
                Ok(Ok(prs)) => {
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
