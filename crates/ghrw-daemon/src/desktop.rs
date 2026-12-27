//! Desktop notifications on Linux, over D-Bus
//! (<https://specifications.freedesktop.org/notification-spec/>).
//!
//! The daemon shows them itself, so they come without any window open. On
//! macOS the menu bar app does this.

use ghrw_core::log::log;
use ghrw_core::notice::Notice;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::Variant;

/// A desktop without a notification service may take long to say so.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// The id of the action that a click on the notification itself means.
const CLICK: &str = "default";

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Variant<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    fn get_capabilities(&self) -> zbus::Result<Vec<String>>;

    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action_key: String) -> zbus::Result<()>;
}

type Opener = Arc<dyn Fn(String) + Send + Sync>;

struct Desktop {
    proxy: NotificationsProxy<'static>,
    /// The body is read as markup.
    markup: bool,
    /// What to open for each notification shown.
    urls: Arc<Mutex<HashMap<u32, String>>>,
    clicks: tokio::task::JoinHandle<()>,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.clicks.abort();
    }
}

fn escape_markup(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Desktop {
    async fn connect(address: Option<&str>, open: Opener) -> zbus::Result<Self> {
        let conn = match address {
            Some(a) => zbus::connection::Builder::address(a).build().await?,
            None => zbus::Connection::session().await?,
        };
        let proxy = NotificationsProxy::new(&conn).await?;
        let markup = proxy
            .get_capabilities()
            .await?
            .iter()
            .any(|c| c == "body-markup");
        let urls: Arc<Mutex<HashMap<u32, String>>> = Arc::default();
        // Subscribed before anything is shown, so no click is missed.
        let mut invoked = proxy.receive_action_invoked().await?;
        let shown = urls.clone();
        let clicks = tokio::spawn(async move {
            while let Some(signal) = invoked.next().await {
                let Ok(args) = signal.args() else { continue };
                if args.action_key != CLICK {
                    continue;
                }
                // Ids of other programs' notifications arrive here too.
                let url = shown.lock().unwrap().remove(&args.id);
                if let Some(url) = url {
                    let open = open.clone();
                    tokio::task::spawn_blocking(move || open(url));
                }
            }
        });
        Ok(Desktop {
            proxy,
            markup,
            urls,
            clicks,
        })
    }

    async fn show(&self, n: &Notice) -> zbus::Result<()> {
        let body = if self.markup {
            escape_markup(&n.body)
        } else {
            n.body.clone()
        };
        let hints = HashMap::from([("desktop-entry", Variant::from(crate::LAUNCHD_LABEL))]);
        let id = self
            .proxy
            .notify(
                "gh-review-watcher",
                0,
                "",
                &n.title,
                &body,
                &[CLICK, "PR を開く"],
                hints,
                -1,
            )
            .await?;
        self.urls.lock().unwrap().insert(id, n.url.clone());
        Ok(())
    }
}

async fn show_with(
    desktop: &mut Option<Desktop>,
    address: Option<&str>,
    open: &Opener,
    n: &Notice,
) -> zbus::Result<()> {
    if desktop.is_none() {
        *desktop = Some(Desktop::connect(address, open.clone()).await?);
    }
    match desktop {
        Some(d) => d.show(n).await,
        None => Ok(()),
    }
}

/// Show every notice until the channel closes. A notice that cannot be shown
/// (no desktop is running) is dropped: the list still has the PR.
async fn run_with(
    mut notices: mpsc::UnboundedReceiver<Notice>,
    address: Option<&str>,
    open: Opener,
) {
    let mut desktop = None;
    let mut failing = false;
    while let Some(n) = notices.recv().await {
        let shown =
            tokio::time::timeout(CALL_TIMEOUT, show_with(&mut desktop, address, &open, &n)).await;
        let error = match shown {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(e.to_string()),
            Err(_) => Some("no answer".to_string()),
        };
        if let Some(e) = &error {
            // Start over with a new connection next time.
            desktop = None;
            // Once per outage; Game Mode has nowhere to show them for hours.
            if !failing {
                log(&format!("Desktop notification failed: {e}"));
            }
        }
        failing = error.is_some();
    }
}

pub async fn run(notices: mpsc::UnboundedReceiver<Notice>) {
    let open: Opener = Arc::new(|url| {
        if let Err(e) = ghrw_core::platform::open_url(&url) {
            log(&e);
        }
    });
    run_with(notices, None, open).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    /// A private session bus, gone when dropped.
    struct Bus {
        child: Child,
        address: String,
    }

    impl Bus {
        /// `None` where there is no dbus-daemon (the Nix build).
        fn start() -> Option<Bus> {
            let mut child = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let mut address = String::new();
            BufReader::new(child.stdout.take()?)
                .read_line(&mut address)
                .ok()?;
            let address = address.trim().to_string();
            if address.is_empty() {
                let _ = child.wait();
                return None;
            }
            Some(Bus { child, address })
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// A stand-in for the desktop: reports what it was asked to show.
    struct FakeDesktop {
        shown: mpsc::UnboundedSender<(String, String, Vec<String>)>,
        next: u32,
    }

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl FakeDesktop {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &mut self,
            _app: String,
            _replaces: u32,
            _icon: String,
            summary: String,
            body: String,
            actions: Vec<String>,
            _hints: HashMap<String, zbus::OwnedVariant>,
            _expire: i32,
        ) -> u32 {
            self.next += 1;
            let _ = self.shown.send((summary, body, actions));
            self.next
        }

        fn get_capabilities(&self) -> Vec<String> {
            vec!["body".into(), "body-markup".into()]
        }

        #[zbus(signal)]
        async fn action_invoked(
            emitter: &zbus::object_server::SignalEmitter<'_>,
            id: u32,
            action_key: String,
        ) -> zbus::Result<()>;
    }

    async fn fake_desktop(
        address: &str,
    ) -> (
        zbus::Connection,
        mpsc::UnboundedReceiver<(String, String, Vec<String>)>,
    ) {
        let (shown, rx) = mpsc::unbounded_channel();
        let conn = zbus::connection::Builder::address(address)
            .name("org.freedesktop.Notifications")
            .serve_at(
                "/org/freedesktop/Notifications",
                FakeDesktop { shown, next: 0 },
            )
            .build()
            .await
            .unwrap();
        (conn, rx)
    }

    async fn soon<T>(what: &str, rx: &mut mpsc::UnboundedReceiver<T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap_or_else(|_| panic!("{what}: nothing came"))
            .unwrap()
    }

    fn a_notice(n: u32) -> Notice {
        Notice {
            title: format!("新着: o/r#{n}"),
            body: "a <b> & c".into(),
            url: format!("https://github.com/o/r/pull/{n}"),
        }
    }

    #[tokio::test]
    async fn shows_notices_and_opens_the_clicked_one() {
        let Some(bus) = Bus::start() else {
            eprintln!("skipped: no dbus-daemon");
            return;
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let (opened_tx, mut opened) = mpsc::unbounded_channel();
        let address = bus.address.clone();
        let task = tokio::spawn(async move {
            let open: Opener = Arc::new(move |url| opened_tx.send(url).unwrap());
            run_with(rx, Some(&address), open).await;
        });

        // No desktop yet: dropped, and the next one still gets through.
        tx.send(a_notice(1)).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (desktop, mut shown) = fake_desktop(&bus.address).await;
        tx.send(a_notice(2)).unwrap();
        let (title, body, actions) = soon("notification", &mut shown).await;
        assert_eq!(title, "新着: o/r#2");
        assert_eq!(body, "a &lt;b&gt; &amp; c");
        assert_eq!(actions[0], "default");
        tx.send(a_notice(3)).unwrap();
        assert_eq!(soon("notification", &mut shown).await.0, "新着: o/r#3");
        // The reply that carries the id may still be on its way.
        tokio::time::sleep(Duration::from_millis(200)).await;

        // Ids count from 1 here: 2 is PR 3. 9 is not ours.
        let emitter =
            zbus::object_server::SignalEmitter::new(&desktop, "/org/freedesktop/Notifications")
                .unwrap();
        for (id, key) in [(9, "default"), (1, "other"), (2, "default")] {
            FakeDesktop::action_invoked(&emitter, id, key.into())
                .await
                .unwrap();
        }
        assert_eq!(
            soon("click", &mut opened).await,
            "https://github.com/o/r/pull/3"
        );
        assert!(opened.try_recv().is_err());

        drop(tx);
        task.await.unwrap();
    }
}
