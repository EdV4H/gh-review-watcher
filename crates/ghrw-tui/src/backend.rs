//! Where the TUI's data comes from: its own watcher (standalone), or the
//! daemon over its socket. Either way the main loop sees [`UiEvent`]s.

use ghrw_core::action;
use ghrw_core::config::Config;
use ghrw_core::github::PullRequest;
use ghrw_core::rules::{self, Policy, RuleTarget};
use ghrw_core::watcher::{self, Snapshot, WatcherEvent};
use ghrw_core::wire;
use ghrw_proto::{self as proto, ClientMsg, ServerMsg};
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

pub enum UiEvent {
    Snapshot {
        snap: Snapshot,
        /// Action names from the daemon's config (remote mode only).
        actions: Option<Vec<String>>,
    },
    Error(String),
    Notice(String),
}

pub enum Backend {
    Local {
        refresh: mpsc::UnboundedSender<()>,
        config: Config,
    },
    Remote {
        tx: mpsc::UnboundedSender<ClientMsg>,
    },
}

impl Backend {
    /// Run the watcher in this process.
    pub fn local(config: Config, events: mpsc::UnboundedSender<UiEvent>) -> Self {
        let (wtx, mut wrx) = mpsc::unbounded_channel();
        let refresh = watcher::spawn_watcher(config.clone(), wtx);
        tokio::spawn(async move {
            while let Some(ev) = wrx.recv().await {
                let ui = match ev {
                    WatcherEvent::Updated(snap) => UiEvent::Snapshot {
                        snap,
                        actions: None,
                    },
                    WatcherEvent::Error(e) => UiEvent::Error(e),
                };
                if events.send(ui).is_err() {
                    break;
                }
            }
        });
        Backend::Local { refresh, config }
    }

    /// Talk to the daemon at `path`, reconnecting if it goes away.
    pub fn remote(path: PathBuf, events: mpsc::UnboundedSender<UiEvent>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(remote_loop(path, rx, events));
        Backend::Remote { tx }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Backend::Local { .. } => "単体",
            Backend::Remote { .. } => "daemon",
        }
    }

    pub fn refresh(&self) {
        match self {
            Backend::Local { refresh, .. } => {
                let _ = refresh.send(());
            }
            Backend::Remote { tx } => {
                let _ = tx.send(ClientMsg::Refresh);
            }
        }
    }

    /// Run the `[[actions]]` entry called `name` on `pr`.
    pub fn run_action(&self, name: &str, pr: &PullRequest) {
        match self {
            Backend::Local { config, refresh } => {
                if let Some(act) = config.actions.iter().find(|a| a.name == name) {
                    action::run_command_then(
                        &act.command,
                        pr,
                        ghrw_core::watcher::refresh_after_action(refresh.clone()),
                    );
                }
            }
            Backend::Remote { tx } => {
                let _ = tx.send(ClientMsg::RunAction {
                    repo: pr.repo().to_string(),
                    number: pr.number,
                    action: name.to_string(),
                });
            }
        }
    }

    /// Append a rule. Returns a message to show now; in remote mode the
    /// daemon's answer follows as a [`UiEvent::Notice`].
    pub fn add_rule(
        &self,
        target: &RuleTarget,
        policy: Policy,
        review_by: chrono::NaiveDate,
    ) -> String {
        match self {
            Backend::Local { refresh, .. } => {
                match rules::append_rule(&rules::rules_path(), target, policy, Some(review_by)) {
                    Ok(id) => {
                        let _ = refresh.send(());
                        added_message(&id, policy, review_by)
                    }
                    Err(e) => format!("ルールを追加できませんでした: {e}"),
                }
            }
            Backend::Remote { tx } => {
                let _ = tx.send(ClientMsg::AddRule {
                    target: wire::target_to_wire(target),
                    policy: policy.id().to_string(),
                    review_by: Some(review_by.format("%Y-%m-%d").to_string()),
                });
                "ルールの追加を daemon に送りました".to_string()
            }
        }
    }
}

pub fn added_message(id: &str, policy: Policy, review_by: chrono::NaiveDate) -> String {
    format!(
        "ルール {id}（{}）を rules.toml に追加しました。見直し日 {review_by}",
        policy.label()
    )
}

/// Convert a daemon message into what the UI shows. `None` for messages the
/// TUI does not display (hello, events).
pub fn ui_event_of(msg: ServerMsg) -> Option<UiEvent> {
    match msg {
        ServerMsg::Snapshot {
            prs,
            warnings,
            auto_actions,
            actions,
            ..
        } => Some(UiEvent::Snapshot {
            snap: Snapshot {
                prs: prs.iter().map(wire::pr_from_wire).collect(),
                warnings,
                auto_actions: auto_actions.iter().map(wire::action_from_wire).collect(),
                ..Snapshot::default()
            },
            actions: Some(actions),
        }),
        ServerMsg::PollError { message } => Some(UiEvent::Error(message)),
        ServerMsg::Ack { ok: false, message } => {
            Some(UiEvent::Notice(format!("daemon: {message}")))
        }
        ServerMsg::Ack { ok: true, message }
            if message != "refreshing" && !message.starts_with("started ") =>
        {
            // add_rule answers with the new rule's id.
            Some(UiEvent::Notice(format!(
                "ルール {message} を rules.toml に追加しました"
            )))
        }
        ServerMsg::Hello { version, .. } if version != proto::PROTOCOL_VERSION => {
            Some(UiEvent::Error(format!(
                "daemon のプロトコル v{version} はこの TUI（v{}）と合いません",
                proto::PROTOCOL_VERSION
            )))
        }
        _ => None,
    }
}

async fn remote_loop(
    path: PathBuf,
    mut outgoing: mpsc::UnboundedReceiver<ClientMsg>,
    events: mpsc::UnboundedSender<UiEvent>,
) {
    loop {
        match UnixStream::connect(&path).await {
            Ok(stream) => {
                let (r, mut w) = stream.into_split();
                let mut lines = BufReader::new(r).lines();
                loop {
                    tokio::select! {
                        line = lines.next_line() => {
                            let Ok(Some(line)) = line else { break };
                            match proto::decode::<ServerMsg>(&line) {
                                Ok(msg) => {
                                    if let Some(ev) = ui_event_of(msg) {
                                        if events.send(ev).is_err() {
                                            return;
                                        }
                                    }
                                }
                                Err(e) => {
                                    let _ = events.send(UiEvent::Error(format!("daemon から読めない行: {e}")));
                                }
                            }
                        }
                        msg = outgoing.recv() => {
                            let Some(msg) = msg else { return };
                            if w.write_all(proto::encode(&msg).as_bytes()).await.is_err() {
                                break;
                            }
                        }
                    }
                }
                if events
                    .send(UiEvent::Error(
                        "daemon との接続が切れました。再接続します".to_string(),
                    ))
                    .is_err()
                {
                    return;
                }
            }
            Err(_) => {
                // Drop requests made while disconnected rather than replaying
                // them later out of context.
                while outgoing.try_recv().is_ok() {}
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_from_daemon_becomes_core_prs() {
        let msg = ServerMsg::Snapshot {
            prs: vec![proto::Pr {
                repo: "o/r".into(),
                number: 4,
                kind: "mine".into(),
                status: Some("ci_failed".into()),
                ..proto::Pr::default()
            }],
            warnings: vec!["w".into()],
            auto_actions: vec![],
            polled_at: String::new(),
            actions: vec!["Approve".into()],
            has_on_select: false,
            has_submit_review: false,
            interval: 0,
        };
        match ui_event_of(msg) {
            Some(UiEvent::Snapshot { snap, actions }) => {
                assert_eq!(snap.prs[0].number, 4);
                assert_eq!(snap.prs[0].kind, ghrw_core::github::PrKind::Mine);
                assert_eq!(snap.warnings, vec!["w"]);
                assert_eq!(actions.unwrap(), vec!["Approve"]);
            }
            _ => panic!("expected a snapshot"),
        }
    }

    #[test]
    fn acks_become_notices_only_when_useful() {
        let ack = |ok, m: &str| ServerMsg::Ack {
            ok,
            message: m.into(),
        };
        assert!(ui_event_of(ack(true, "refreshing")).is_none());
        assert!(ui_event_of(ack(true, "started 'x' on o/r#1")).is_none());
        assert!(matches!(
            ui_event_of(ack(true, "author-a")),
            Some(UiEvent::Notice(_))
        ));
        assert!(matches!(
            ui_event_of(ack(false, "boom")),
            Some(UiEvent::Notice(_))
        ));
    }
}
