use super::*;
use ghrw_core::github::{PrKind, RepoInfo};
use ghrw_core::poll::StatusChange;
use ghrw_core::status::Status;
use ghrw_core::store::AutoAction;
use ghrw_core::verdict::Verdict;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::{timeout, Duration};

fn pr(n: u64, status: Status) -> PullRequest {
    PullRequest {
        repository: RepoInfo {
            name_with_owner: "o/r".into(),
        },
        number: n,
        kind: PrKind::Mine,
        status: Some(status),
        ..PullRequest::default()
    }
}

struct Harness {
    events: mpsc::UnboundedSender<WatcherEvent>,
    refreshes: mpsc::UnboundedReceiver<()>,
    path: PathBuf,
    _dir: PathBuf,
}

async fn start(config: Config) -> Harness {
    let dir = std::env::temp_dir().join(format!("ghrw-d-{}-{}", std::process::id(), rand_suffix()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("d.sock");
    claim_socket(&path).await.unwrap();
    let listener = UnixListener::bind(&path).unwrap();
    let (etx, erx) = mpsc::unbounded_channel();
    let (rtx, rrx) = mpsc::unbounded_channel();
    tokio::spawn(serve(listener, erx, rtx, config, None));
    Harness {
        events: etx,
        refreshes: rrx,
        path,
        _dir: dir,
    }
}

/// Unique per call within this process. The clock alone is not: macOS
/// gives microseconds, so tests starting together got the same directory.
fn rand_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

struct Client {
    lines: tokio::io::Lines<BufReader<OwnedReadHalf>>,
    write: OwnedWriteHalf,
}

impl Client {
    async fn connect(path: &Path) -> Self {
        let (r, w) = UnixStream::connect(path).await.unwrap().into_split();
        Self {
            lines: BufReader::new(r).lines(),
            write: w,
        }
    }

    /// The next reply, skipping snapshots broadcast meanwhile (a running
    /// action re-sends the snapshot when it starts and ends).
    async fn recv_ack(&mut self) -> ServerMsg {
        loop {
            match self.recv().await {
                ServerMsg::Snapshot { .. } => continue,
                other => return other,
            }
        }
    }

    async fn recv(&mut self) -> ServerMsg {
        let line = timeout(Duration::from_secs(5), self.lines.next_line())
            .await
            .expect("timed out waiting for the daemon")
            .unwrap()
            .expect("daemon closed the connection");
        proto::decode(&line).unwrap()
    }

    async fn send(&mut self, msg: &ClientMsg) {
        self.write
            .write_all(proto::encode(msg).as_bytes())
            .await
            .unwrap();
    }
}

fn snapshot(prs: Vec<PullRequest>) -> Snapshot {
    Snapshot {
        prs,
        ..Snapshot::default()
    }
}

#[tokio::test]
async fn new_client_gets_hello_then_latest_snapshot() {
    let h = start(Config::default()).await;
    h.events
        .send(WatcherEvent::Updated(snapshot(vec![pr(1, Status::Ready)])))
        .unwrap();
    // Let the server take the event before the client connects.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut c = Client::connect(&h.path).await;
    assert!(matches!(
        c.recv().await,
        ServerMsg::Hello { version: 1, .. }
    ));
    match c.recv().await {
        ServerMsg::Snapshot { prs, .. } => {
            assert_eq!(prs.len(), 1);
            assert_eq!(prs[0].status.as_deref(), Some("ready"));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn polls_are_broadcast_with_events_after_the_snapshot() {
    let h = start(Config::default()).await;
    let mut a = Client::connect(&h.path).await;
    let mut b = Client::connect(&h.path).await;
    a.recv().await; // hello
    b.recv().await;
    let mut snap = snapshot(vec![pr(2, Status::CiFailed)]);
    snap.changes = vec![StatusChange {
        pr: pr(2, Status::CiFailed),
        from: Some(Status::WaitingReview),
        to: Some(Status::CiFailed),
    }];
    h.events.send(WatcherEvent::Updated(snap)).unwrap();
    for c in [&mut a, &mut b] {
        assert!(matches!(c.recv().await, ServerMsg::Snapshot { .. }));
        match c.recv().await {
            ServerMsg::Event { event } => {
                let proto::Event::StatusChanged { from, to, .. } = *event else {
                    panic!("{event:?}")
                };
                assert_eq!(from.as_deref(), Some("waiting_review"));
                assert_eq!(to.as_deref(), Some("ci_failed"));
            }
            other => panic!("{other:?}"),
        }
    }
    h.events
        .send(WatcherEvent::Error("gh failed".into()))
        .unwrap();
    assert!(matches!(a.recv().await, ServerMsg::PollError { .. }));
}

#[tokio::test]
async fn only_new_auto_actions_become_events() {
    let h = start(Config::default()).await;
    let mut c = Client::connect(&h.path).await;
    c.recv().await;
    let act = |n: u64| AutoAction {
        at: format!("2026-12-20T00:00:0{n}Z"),
        repo: "o/r".into(),
        number: n,
        action: "approve".into(),
        ..AutoAction::default()
    };
    let mut first = snapshot(vec![]);
    first.auto_actions = vec![act(1)];
    h.events.send(WatcherEvent::Updated(first)).unwrap();
    assert!(matches!(c.recv().await, ServerMsg::Snapshot { .. }));
    let mut second = snapshot(vec![]);
    second.auto_actions = vec![act(2), act(1)];
    h.events.send(WatcherEvent::Updated(second)).unwrap();
    assert!(matches!(c.recv().await, ServerMsg::Snapshot { .. }));
    match c.recv().await {
        ServerMsg::Event { event } => match *event {
            proto::Event::AutoAction { action } => assert_eq!(action.number, 2),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn requests_are_acknowledged() {
    let config = Config {
        actions: vec![ActionCommand {
            name: "noop".into(),
            command: "true".into(),
            when: None,
            recommend: Vec::new(),
        }],
        ..Config::default()
    };
    let mut h = start(config).await;
    h.events
        .send(WatcherEvent::Updated(snapshot(vec![pr(3, Status::Draft)])))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut c = Client::connect(&h.path).await;
    c.recv().await; // hello
    c.recv().await; // snapshot

    c.send(&ClientMsg::Refresh).await;
    assert!(matches!(
        c.recv_ack().await,
        ServerMsg::Ack { ok: true, .. }
    ));
    timeout(Duration::from_secs(5), h.refreshes.recv())
        .await
        .unwrap()
        .unwrap();

    c.send(&ClientMsg::RunAction {
        repo: "o/r".into(),
        number: 3,
        action: "noop".into(),
    })
    .await;
    match c.recv_ack().await {
        ServerMsg::Ack { ok, message } => {
            assert!(ok && message.starts_with("started "), "{message}")
        }
        other => panic!("{other:?}"),
    }
    // The action finishing asks for a poll.
    timeout(Duration::from_secs(5), h.refreshes.recv())
        .await
        .unwrap()
        .unwrap();

    c.send(&ClientMsg::RunAction {
        repo: "o/r".into(),
        number: 99,
        action: "noop".into(),
    })
    .await;
    assert!(matches!(
        c.recv_ack().await,
        ServerMsg::Ack { ok: false, .. }
    ));

    c.send(&ClientMsg::AddRule {
        target: proto::RuleTarget::Author("x".into()),
        policy: "autopilot".into(),
        review_by: None,
    })
    .await;
    match c.recv_ack().await {
        ServerMsg::Ack { ok, message } => assert!(!ok && message.contains("autopilot")),
        other => panic!("{other:?}"),
    }

    // No [on_select] in this config.
    c.send(&ClientMsg::Select {
        repo: "o/r".into(),
        number: 3,
    })
    .await;
    match c.recv_ack().await {
        ServerMsg::Ack { ok, message } => assert!(!ok && message.contains("on_select")),
        other => panic!("{other:?}"),
    }

    c.write.write_all(b"not json\n").await.unwrap();
    assert!(matches!(
        c.recv_ack().await,
        ServerMsg::Ack { ok: false, .. }
    ));
}

#[tokio::test]
async fn submit_review_pipes_the_draft_to_the_command() {
    let out = std::env::temp_dir().join(format!("ghrw-submit-{}", rand_suffix()));
    let config = Config {
        submit_review: Some(ghrw_core::config::SelectCommand {
            command: format!("cat > {}", out.display()),
        }),
        ..Config::default()
    };
    let mut h = start(config).await;
    h.events
        .send(WatcherEvent::Updated(snapshot(vec![pr(3, Status::Decide)])))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut c = Client::connect(&h.path).await;
    c.recv().await; // hello
    match c.recv().await {
        ServerMsg::Snapshot {
            has_submit_review, ..
        } => assert!(has_submit_review),
        other => panic!("{other:?}"),
    }

    let draft = proto::ReviewDraft {
        sha: "abc".into(),
        event: "COMMENT".into(),
        body: String::new(),
        comments: vec![proto::InlineComment {
            path: "a.rs".into(),
            line_start: 3,
            line_end: None,
            body: "here".into(),
        }],
    };
    let bad = proto::ReviewDraft {
        event: "DISMISS".into(),
        ..draft.clone()
    };
    c.send(&ClientMsg::SubmitReview {
        repo: "o/r".into(),
        number: 3,
        review: bad,
    })
    .await;
    match c.recv_ack().await {
        ServerMsg::Ack { ok, message } => assert!(!ok && message.contains("DISMISS")),
        other => panic!("{other:?}"),
    }
    let empty = proto::ReviewDraft {
        comments: vec![],
        ..draft.clone()
    };
    c.send(&ClientMsg::SubmitReview {
        repo: "o/r".into(),
        number: 3,
        review: empty,
    })
    .await;
    assert!(matches!(
        c.recv_ack().await,
        ServerMsg::Ack { ok: false, .. }
    ));

    c.send(&ClientMsg::SubmitReview {
        repo: "o/r".into(),
        number: 3,
        review: draft.clone(),
    })
    .await;
    match c.recv_ack().await {
        ServerMsg::Ack { ok, message } => assert!(ok, "{message}"),
        other => panic!("{other:?}"),
    }
    // The command finishing asks for a poll.
    timeout(Duration::from_secs(5), h.refreshes.recv())
        .await
        .unwrap()
        .unwrap();
    let written = std::fs::read_to_string(&out).unwrap();
    assert_eq!(
        proto::decode::<proto::ReviewDraft>(&written).unwrap(),
        draft
    );
    let _ = std::fs::remove_file(&out);
}

#[tokio::test]
async fn select_runs_on_select() {
    let marker = std::env::temp_dir().join(format!("ghrw-select-{}", rand_suffix()));
    let config = Config {
        on_select: Some(ghrw_core::config::SelectCommand {
            command: format!("echo {{number}} > {}", marker.display()),
        }),
        ..Config::default()
    };
    let h = start(config).await;
    h.events
        .send(WatcherEvent::Updated(snapshot(vec![pr(3, Status::Draft)])))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut c = Client::connect(&h.path).await;
    c.recv().await; // hello
    match c.recv().await {
        ServerMsg::Snapshot { has_on_select, .. } => assert!(has_on_select),
        other => panic!("{other:?}"),
    }
    c.send(&ClientMsg::Select {
        repo: "o/r".into(),
        number: 3,
    })
    .await;
    assert!(matches!(
        c.recv_ack().await,
        ServerMsg::Ack { ok: true, .. }
    ));
    for _ in 0..50 {
        // The shell creates the file before the command writes to it.
        if std::fs::read_to_string(&marker).is_ok_and(|s| s.ends_with('\n')) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(std::fs::read_to_string(&marker).unwrap().trim(), "3");
    let _ = std::fs::remove_file(&marker);
}

#[tokio::test]
async fn second_daemon_refuses_a_live_socket() {
    let h = start(Config::default()).await;
    let err = claim_socket(&h.path).await.unwrap_err();
    assert!(err.contains("already"), "{err}");
}

#[tokio::test]
async fn stale_socket_file_is_replaced() {
    let dir = std::env::temp_dir().join(format!("ghrw-stale-{}", rand_suffix()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("d.sock");
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    assert!(path.exists());
    // Other tests start commands meanwhile, and a child just forked holds a
    // copy of the listener until it execs. The socket is stale after that.
    while std::os::unix::net::UnixStream::connect(&path).is_ok() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    claim_socket(&path).await.unwrap();
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plist_runs_daemon_with_path() {
    let p = launchd_plist(
        Path::new("/opt/bin/gh-review-watcher"),
        "/opt/homebrew/bin:/usr/bin",
        Path::new("/Users/me/.local/state/gh-review-watcher"),
    );
    assert!(p.contains("<string>/opt/bin/gh-review-watcher</string>\n    <string>daemon</string>"));
    assert!(p.contains("<string>/opt/homebrew/bin:/usr/bin</string>"));
    assert!(p.contains(LAUNCHD_LABEL));
}

#[test]
fn snapshot_lists_the_actions_each_pr_can_use() {
    let action = |name: &str, status: &[&str], recommend: &[&str]| ActionCommand {
        name: name.into(),
        command: "true".into(),
        when: (!status.is_empty()).then(|| ghrw_core::config::When {
            status: status.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }),
        recommend: recommend.iter().map(|s| s.to_string()).collect(),
    };
    let config = Config {
        actions: vec![
            action("anywhere", &[], &[]),
            action("decide-only", &["decide"], &["comment", "request_changes"]),
        ],
        ..Config::default()
    };
    let verdict = |sha: &str| Verdict {
        state: VerdictState::Done,
        reviewed_sha: sha.into(),
        recommend: Some("request_changes".into()),
        ..Verdict::default()
    };
    let mut decide = pr(1, Status::Decide);
    decide.detail.head_sha = "h1".into();
    decide.verdict = Some(verdict("h1"));
    let mut pushed = pr(3, Status::Decide);
    pushed.detail.head_sha = "h2".into();
    pushed.verdict = Some(verdict("h1"));
    let snap = snapshot(vec![decide, pr(2, Status::Ready), pushed]);
    let ServerMsg::Snapshot { prs, actions, .. } = snapshot_msg(&snap, &config, &[], "t") else {
        panic!("not a snapshot");
    };
    assert_eq!(actions, vec!["anywhere", "decide-only"]);
    assert_eq!(prs[0].actions, vec!["anywhere", "decide-only"]);
    assert_eq!(prs[0].recommended_action.as_deref(), Some("decide-only"));
    assert_eq!(prs[1].actions, vec!["anywhere"]);
    assert_eq!(prs[1].recommended_action, None);
    // The verdict is for an older head, so it recommends nothing.
    assert_eq!(prs[2].recommended_action, None);
}

#[tokio::test]
async fn running_actions_show_in_the_snapshot_until_they_finish() {
    let config = Config {
        actions: vec![ActionCommand {
            name: "slow".into(),
            command: "sleep 1".into(),
            when: None,
            recommend: Vec::new(),
        }],
        ..Config::default()
    };
    let mut h = start(config).await;
    h.events
        .send(WatcherEvent::Updated(snapshot(vec![
            pr(3, Status::Draft),
            pr(4, Status::Draft),
        ])))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut c = Client::connect(&h.path).await;
    c.recv().await; // hello
    c.recv().await; // snapshot

    let run = ClientMsg::RunAction {
        repo: "o/r".into(),
        number: 3,
        action: "slow".into(),
    };
    c.send(&run).await;
    let mut acked = false;
    let mut saw_running = false;
    while !(acked && saw_running) {
        match c.recv().await {
            ServerMsg::Ack { ok, message } => {
                assert!(ok, "{message}");
                acked = true;
            }
            ServerMsg::Snapshot { prs, .. } => {
                assert_eq!(prs[0].running, vec!["slow"]);
                assert!(prs[1].running.is_empty());
                saw_running = true;
            }
            other => panic!("{other:?}"),
        }
    }

    // A second press while it runs is refused.
    c.send(&run).await;
    match c.recv_ack().await {
        ServerMsg::Ack { ok, message } => assert!(!ok && message.contains("already running")),
        other => panic!("{other:?}"),
    }

    // When it ends the snapshot comes again without it, then a poll is asked for.
    loop {
        if let ServerMsg::Snapshot { prs, .. } = c.recv().await {
            if prs[0].running.is_empty() {
                break;
            }
        }
    }
    timeout(Duration::from_secs(5), h.refreshes.recv())
        .await
        .unwrap()
        .unwrap();
}
