//! The daemon: the only process that polls GitHub and runs hooks, so any
//! number of clients (TUI, GUI) can be open without hooks running twice.
//!
//! It serves [`ghrw_proto`] messages, one JSON object per line, on a Unix
//! socket at [`socket_path`]. See `launchd_plist` (macOS) and [`service`]
//! (Linux) for running it at login.

#[cfg(target_os = "linux")]
mod desktop;
pub mod env;
#[cfg(unix)]
pub mod service;

use chrono::{NaiveDate, Utc};
use ghrw_core::action;
use ghrw_core::config::{ActionCommand, Config};
use ghrw_core::github::PullRequest;
use ghrw_core::log::log;
use ghrw_core::notice::{notice, Notice};
use ghrw_core::rules::{self, Policy};
use ghrw_core::store;
use ghrw_core::verdict::VerdictState;
use ghrw_core::watcher::{self, Snapshot, WatcherEvent};
use ghrw_core::wire;
use ghrw_proto::{self as proto, ClientMsg, ServerMsg};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc};

/// `~/.local/state/gh-review-watcher/daemon.sock` (next to `state.db`).
pub fn socket_path() -> PathBuf {
    store::default_path().with_file_name("daemon.sock")
}

/// Make `path` ready to bind: fail if a daemon already answers there, remove
/// a stale socket file otherwise.
pub async fn claim_socket(path: &Path) -> Result<(), String> {
    if UnixStream::connect(path).await.is_ok() {
        return Err(format!(
            "another daemon is already listening on {}",
            path.display()
        ));
    }
    if path.exists() {
        std::fs::remove_file(path)
            .map_err(|e| format!("Failed to remove stale {}: {e}", path.display()))?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Bind the socket, start polling, and serve until the process ends.
pub async fn run(config: Config) -> Result<(), String> {
    let path = socket_path();
    claim_socket(&path).await?;
    let listener =
        UnixListener::bind(&path).map_err(|e| format!("Failed to bind {}: {e}", path.display()))?;
    restrict_permissions(&path);
    log(&format!("Daemon listening on {}", path.display()));
    eprintln!("gh-review-watcher daemon: listening on {}", path.display());

    let (tx, rx) = mpsc::unbounded_channel();
    let refresh = watcher::spawn_watcher(config.clone(), tx);
    let notices = spawn_notifier(&config);
    serve(listener, rx, refresh, config, notices).await;
    Ok(())
}

/// Where to send what the user should see, if this daemon shows it.
#[cfg(target_os = "linux")]
fn spawn_notifier(config: &Config) -> Option<mpsc::UnboundedSender<Notice>> {
    if !config.notify.desktop {
        return None;
    }
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(desktop::run(rx));
    Some(tx)
}

/// The menu bar app shows them on macOS.
#[cfg(not(target_os = "linux"))]
fn spawn_notifier(_config: &Config) -> Option<mpsc::UnboundedSender<Notice>> {
    None
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

/// What every client gets on connect, kept up to date by the poll loop.
#[derive(Default)]
struct Shared {
    snapshot_line: Option<String>,
    /// The last poll, to rebuild the snapshot when `running` changes.
    last: Snapshot,
    polled_at: String,
    /// Actions running now: (repo, number, action name).
    running: Vec<RunningKey>,
}

type RunningKey = (String, u64, String);

impl Shared {
    fn prs(&self) -> &[PullRequest] {
        &self.last.prs
    }

    /// Re-encode the snapshot (after a poll or a change in `running`).
    fn rebuild(&mut self, config: &Config) -> Option<String> {
        if self.polled_at.is_empty() {
            return None;
        }
        let msg = snapshot_msg(&self.last, config, &self.running, &self.polled_at);
        let line = proto::encode(&msg);
        self.snapshot_line = Some(line.clone());
        Some(line)
    }
}

/// Mark an action as running (`on`) or done, and tell every client.
/// Starting one that already runs returns false.
fn set_running(
    shared: &mut Shared,
    config: &Config,
    bcast: &broadcast::Sender<String>,
    key: &RunningKey,
    on: bool,
) -> bool {
    let present = shared.running.contains(key);
    if on == present {
        return !on;
    }
    if on {
        shared.running.push(key.clone());
    } else {
        shared.running.retain(|k| k != key);
    }
    if let Some(line) = shared.rebuild(config) {
        let _ = bcast.send(line);
    }
    true
}

/// The `done` callback for a running action: clear the loading state, then
/// poll again so the result shows.
fn finish_running(ctx: &ClientCtx, key: RunningKey) -> impl FnOnce() + Send + 'static {
    let shared = ctx.shared.clone();
    let config = ctx.config.clone();
    let bcast = ctx.bcast_tx.clone();
    let refresh = ghrw_core::watcher::refresh_after_action(ctx.refresh.clone());
    move || {
        {
            let mut s = shared.lock().unwrap();
            set_running(&mut s, &config, &bcast, &key, false);
        }
        refresh();
    }
}

/// Serve clients on `listener`, broadcasting what `events` delivers.
/// Separate from [`run`] so tests can feed snapshots without `gh`.
pub async fn serve(
    listener: UnixListener,
    mut events: mpsc::UnboundedReceiver<WatcherEvent>,
    refresh: mpsc::UnboundedSender<()>,
    config: Config,
    notices: Option<mpsc::UnboundedSender<Notice>>,
) {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (bcast, _) = broadcast::channel::<String>(256);
    let config = Arc::new(config);
    let mut seen_actions: Option<HashSet<(String, String, u64, String)>> = None;

    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let ctx = ClientCtx {
                        shared: shared.clone(),
                        bcast: bcast.subscribe(),
                        bcast_tx: bcast.clone(),
                        refresh: refresh.clone(),
                        config: config.clone(),
                    };
                    tokio::spawn(handle_client(stream, ctx));
                }
                Err(e) => log(&format!("accept failed: {e}")),
            },
            ev = events.recv() => {
                let Some(ev) = ev else { break };
                for line in on_watcher_event(ev, &shared, &config, &mut seen_actions, notices.as_ref()) {
                    // No receivers is fine: nobody is connected.
                    let _ = bcast.send(line);
                }
            }
        }
    }
}

/// Turn one watcher event into lines to broadcast, updating `shared`.
fn on_watcher_event(
    ev: WatcherEvent,
    shared: &Mutex<Shared>,
    config: &Config,
    seen_actions: &mut Option<HashSet<(String, String, u64, String)>>,
    notices: Option<&mpsc::UnboundedSender<Notice>>,
) -> Vec<String> {
    match ev {
        WatcherEvent::Error(message) => vec![proto::encode(&ServerMsg::PollError { message })],
        WatcherEvent::Updated(snap) => {
            let mut lines = Vec::new();
            for event in events_of(&snap, seen_actions) {
                if let (Some(tx), Some(n)) = (notices, notice(&event)) {
                    let _ = tx.send(n);
                }
                lines.push(proto::encode(&ServerMsg::Event {
                    event: Box::new(event),
                }));
            }
            let mut s = shared.lock().unwrap();
            s.last = snap;
            s.polled_at = Utc::now().to_rfc3339();
            // The snapshot goes first so clients see the state the events refer to.
            if let Some(line) = s.rebuild(config) {
                lines.insert(0, line);
            }
            lines
        }
    }
}

/// Reject drafts the command could only fail on.
fn check_review(r: &proto::ReviewDraft) -> Result<(), String> {
    if !proto::REVIEW_EVENTS.contains(&r.event.as_str()) {
        return Err(format!("unknown review event '{}'", r.event));
    }
    if r.sha.is_empty() {
        return Err("the review has no commit".to_string());
    }
    if r.comments.is_empty() && r.body.trim().is_empty() && r.event != "APPROVE" {
        return Err("nothing to send".to_string());
    }
    if let Some(c) = r
        .comments
        .iter()
        .find(|c| c.path.is_empty() || c.line_start == 0 || c.body.trim().is_empty())
    {
        return Err(format!(
            "comment on '{}' needs a path, a line and a body",
            c.path
        ));
    }
    Ok(())
}

/// The first usable action standing for what the verdict on the current head
/// recommends.
fn recommended(pr: &PullRequest, usable: &[&ActionCommand]) -> Option<String> {
    let v = pr.verdict.as_ref()?;
    if v.state != VerdictState::Done || !v.is_for(&pr.detail.head_sha) {
        return None;
    }
    let rec = v.recommend.as_deref()?;
    usable
        .iter()
        .find(|a| a.recommend.iter().any(|r| r == rec))
        .map(|a| a.name.clone())
}

fn snapshot_msg(
    snap: &Snapshot,
    config: &Config,
    running: &[RunningKey],
    polled_at: &str,
) -> ServerMsg {
    ServerMsg::Snapshot {
        prs: snap
            .prs
            .iter()
            .map(|pr| {
                let mut w = wire::pr_to_wire(pr);
                // Buttons for this PR: the actions whose `when` matches it.
                let usable: Vec<_> = config
                    .actions
                    .iter()
                    .filter(|a| a.matches(pr, None))
                    .collect();
                w.recommended_action = recommended(pr, &usable);
                w.summary_action = usable
                    .iter()
                    .find(|a| a.makes_summary())
                    .map(|a| a.name.clone());
                w.actions = usable.iter().map(|a| a.name.clone()).collect();
                w.running = running
                    .iter()
                    .filter(|(r, n, _)| r == pr.repo() && *n == pr.number)
                    .map(|(_, _, name)| name.clone())
                    .collect();
                w
            })
            .collect(),
        warnings: snap.warnings.clone(),
        auto_actions: snap.auto_actions.iter().map(wire::action_to_wire).collect(),
        polled_at: polled_at.to_string(),
        actions: config.actions.iter().map(|a| a.name.clone()).collect(),
        has_on_select: config.on_select.is_some(),
        has_submit_review: config.submit_review.is_some(),
        interval: config.interval,
    }
}

fn events_of(
    snap: &Snapshot,
    seen_actions: &mut Option<HashSet<(String, String, u64, String)>>,
) -> Vec<proto::Event> {
    let mut out: Vec<proto::Event> = Vec::new();
    out.extend(snap.new_prs.iter().map(|pr| proto::Event::NewPr {
        pr: wire::pr_to_wire(pr),
    }));
    out.extend(snap.removed.iter().map(|pr| proto::Event::Removed {
        pr: wire::pr_to_wire(pr),
    }));
    out.extend(snap.changes.iter().map(|c| proto::Event::StatusChanged {
        pr: wire::pr_to_wire(&c.pr),
        from: c.from.map(|s| s.id().to_string()),
        to: c.to.map(|s| s.id().to_string()),
    }));
    let key = |a: &ghrw_core::store::AutoAction| {
        (a.at.clone(), a.repo.clone(), a.number, a.action.clone())
    };
    let current: HashSet<_> = snap.auto_actions.iter().map(key).collect();
    if let Some(seen) = seen_actions.as_ref() {
        // Oldest first, like they happened.
        for a in snap.auto_actions.iter().rev() {
            if !seen.contains(&key(a)) {
                out.push(proto::Event::AutoAction {
                    action: wire::action_to_wire(a),
                });
            }
        }
    }
    *seen_actions = Some(current);
    out
}

struct ClientCtx {
    shared: Arc<Mutex<Shared>>,
    bcast: broadcast::Receiver<String>,
    bcast_tx: broadcast::Sender<String>,
    refresh: mpsc::UnboundedSender<()>,
    config: Arc<Config>,
}

async fn handle_client(stream: UnixStream, mut ctx: ClientCtx) {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();

    let hello = proto::encode(&ServerMsg::Hello {
        version: proto::PROTOCOL_VERSION,
        pid: std::process::id(),
    });
    let initial = ctx.shared.lock().unwrap().snapshot_line.clone();
    if write.write_all(hello.as_bytes()).await.is_err() {
        return;
    }
    if let Some(line) = initial {
        if write.write_all(line.as_bytes()).await.is_err() {
            return;
        }
    }

    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let reply = match proto::decode::<ClientMsg>(&line) {
                    Ok(msg) => handle_request(msg, &ctx),
                    Err(e) => ServerMsg::Ack { ok: false, message: format!("bad request: {e}") },
                };
                if write.write_all(proto::encode(&reply).as_bytes()).await.is_err() {
                    break;
                }
            }
            msg = ctx.bcast.recv() => {
                let line = match msg {
                    Ok(line) => line,
                    // Fell behind: the latest snapshot replaces what was missed.
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        match ctx.shared.lock().unwrap().snapshot_line.clone() {
                            Some(l) => l,
                            None => continue,
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if write.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
        }
    }
}

fn ack(ok: bool, message: impl Into<String>) -> ServerMsg {
    ServerMsg::Ack {
        ok,
        message: message.into(),
    }
}

fn handle_request(msg: ClientMsg, ctx: &ClientCtx) -> ServerMsg {
    match msg {
        ClientMsg::Refresh => {
            let _ = ctx.refresh.send(());
            ack(true, "refreshing")
        }
        ClientMsg::RunAction {
            repo,
            number,
            action: name,
        } => {
            let Some(act) = ctx.config.actions.iter().find(|a| a.name == name) else {
                return ack(false, format!("no action named '{name}'"));
            };
            let mut shared = ctx.shared.lock().unwrap();
            let Some(pr) = shared
                .prs()
                .iter()
                .find(|p| p.repo() == repo && p.number == number)
                .cloned()
            else {
                return ack(false, format!("{repo}#{number} is not in the list"));
            };
            let key = (repo.clone(), number, name.clone());
            if !set_running(&mut shared, &ctx.config, &ctx.bcast_tx, &key, true) {
                return ack(
                    false,
                    format!("'{name}' is already running on {repo}#{number}"),
                );
            }
            drop(shared);
            action::run_command_then(&act.command, &pr, finish_running(ctx, key));
            ack(true, format!("started '{name}' on {repo}#{number}"))
        }
        ClientMsg::Select { repo, number } => {
            let Some(on_select) = &ctx.config.on_select else {
                return ack(false, "no [on_select] in config.toml".to_string());
            };
            let shared = ctx.shared.lock().unwrap();
            let Some(pr) = shared
                .prs()
                .iter()
                .find(|p| p.repo() == repo && p.number == number)
            else {
                return ack(false, format!("{repo}#{number} is not in the list"));
            };
            action::run_command(&on_select.command, pr);
            ack(true, format!("started on_select on {repo}#{number}"))
        }
        ClientMsg::SubmitReview {
            repo,
            number,
            review,
        } => {
            let Some(submit) = &ctx.config.submit_review else {
                return ack(false, "no [submit_review] in config.toml".to_string());
            };
            if let Err(why) = check_review(&review) {
                return ack(false, why);
            }
            let mut shared = ctx.shared.lock().unwrap();
            let Some(pr) = shared
                .prs()
                .iter()
                .find(|p| p.repo() == repo && p.number == number)
                .cloned()
            else {
                return ack(false, format!("{repo}#{number} is not in the list"));
            };
            let key = (repo.clone(), number, proto::SUBMIT_REVIEW.to_string());
            if !set_running(&mut shared, &ctx.config, &ctx.bcast_tx, &key, true) {
                return ack(
                    false,
                    format!("a review is already being sent on {repo}#{number}"),
                );
            }
            drop(shared);
            let input = proto::encode(&review);
            action::run_command_with_input_then(
                &submit.command,
                &pr,
                input,
                finish_running(ctx, key),
            );
            ack(
                true,
                format!(
                    "started submit_review ({}, {} comments) on {repo}#{number}",
                    review.event,
                    review.comments.len()
                ),
            )
        }
        ClientMsg::AddRule {
            target,
            policy,
            review_by,
        } => {
            let Some(policy) = Policy::from_id(&policy) else {
                return ack(false, format!("unknown policy '{policy}'"));
            };
            let review_by = match review_by.as_deref().map(str::parse::<NaiveDate>) {
                None => None,
                Some(Ok(d)) => Some(d),
                Some(Err(e)) => return ack(false, format!("bad review_by: {e}")),
            };
            match rules::append_rule(
                &rules::rules_path(),
                &wire::target_from_wire(&target),
                policy,
                review_by,
            ) {
                Ok(id) => {
                    let _ = ctx.refresh.send(());
                    ack(true, id)
                }
                Err(e) => ack(false, e),
            }
        }
    }
}

/// A launchd agent definition that runs `exe daemon` at login and keeps it
/// alive. `path` becomes the agent's PATH, so hooks find `gh`, `claude`, etc.
pub fn launchd_plist(exe: &Path, path: &str, log_dir: &Path) -> String {
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
    let exe = esc(&exe.display().to_string());
    let out = esc(&log_dir.join("daemon.out.log").display().to_string());
    let err = esc(&log_dir.join("daemon.err.log").display().to_string());
    let path = esc(path);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LAUNCHD_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>daemon</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>{path}</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>Background</string>
  <key>StandardOutPath</key>
  <string>{out}</string>
  <key>StandardErrorPath</key>
  <string>{err}</string>
</dict>
</plist>
"#
    )
}

pub const LAUNCHD_LABEL: &str = "io.github.edv4h.gh-review-watcher";

#[cfg(test)]
mod tests;
