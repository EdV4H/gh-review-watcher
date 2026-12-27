//! The tray icon (StatusNotifierItem): how many PRs wait on the viewer. A
//! click opens the window.

use iced::futures::channel::mpsc::{self as events, Sender};
use iced::futures::{SinkExt, Stream};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
use ksni::{Icon, ToolTip, TrayMethods};
use tokio::sync::mpsc;

pub const APP_ID: &str = "io.github.edv4h.gh-review-watcher";

/// What the icon shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// PRs waiting on the viewer.
    pub count: usize,
    /// Why the count may be out of date, if it may.
    pub problem: Option<String>,
    /// The icon starts at login.
    pub at_login: bool,
}

impl Status {
    fn text(&self) -> String {
        match (&self.problem, self.count) {
            (Some(problem), _) => format!("daemon: {problem}"),
            (None, 0) => "今やることはありません".to_string(),
            (None, n) => format!("今やること {n} 件"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The service runs; new states go into the sender.
    Ready(mpsc::UnboundedSender<Status>),
    /// Whether the desktop shows tray icons right now.
    Shown(bool),
    Clicked,
    Refresh,
    AtLogin(bool),
    Quit,
}

struct Tray {
    status: Status,
    events: events::UnboundedSender<Event>,
}

impl Tray {
    fn send(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        APP_ID.into()
    }

    fn title(&self) -> String {
        "gh-review-watcher".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        [22, 44, 64]
            .iter()
            .map(|size| icon(*size, &self.status))
            .collect()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "gh-review-watcher".into(),
            description: self.status.text(),
            ..ToolTip::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        self.send(Event::Clicked);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let item = |label: &str, event: Event| {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |tray: &mut Self, _| tray.send(event.clone())),
                ..StandardItem::default()
            }
            .into()
        };
        vec![
            StandardItem {
                label: self.status.text(),
                enabled: false,
                ..StandardItem::default()
            }
            .into(),
            MenuItem::Separator,
            item("一覧を開く／閉じる", Event::Clicked),
            item("取り直す", Event::Refresh),
            MenuItem::Separator,
            CheckmarkItem {
                label: "ログイン時に起動する".into(),
                checked: self.status.at_login,
                activate: Box::new(|tray: &mut Self, _| {
                    tray.send(Event::AtLogin(!tray.status.at_login))
                }),
                ..CheckmarkItem::default()
            }
            .into(),
            item("終了", Event::Quit),
        ]
    }

    fn tray_available(&self) {
        self.send(Event::Shown(true));
    }

    fn tray_unavailable(&self, _reason: ksni::Error) -> bool {
        self.send(Event::Shown(false));
        // Keep going: at login this may start before the panel does.
        true
    }
}

pub fn run() -> impl Stream<Item = Event> {
    iced::stream::channel(10, async |mut out: Sender<Event>| {
        let (events, mut clicks) = events::unbounded();
        let tray = Tray {
            status: Status::default(),
            events,
        };
        let handle = match tray.assume_sni_available(true).spawn().await {
            Ok(handle) => handle,
            // No session bus at all.
            Err(e) => {
                ghrw_core::log::log(&format!("No tray icon: {e}"));
                let _ = out.send(Event::Shown(false)).await;
                return;
            }
        };
        let (tx, mut states) = mpsc::unbounded_channel();
        if out.send(Event::Ready(tx)).await.is_err() {
            return;
        }
        loop {
            use iced::futures::StreamExt;
            tokio::select! {
                event = clicks.next() => {
                    let Some(event) = event else { return };
                    if out.send(event).await.is_err() {
                        return;
                    }
                }
                status = states.recv() => {
                    let Some(status) = status else { return };
                    handle.update(|tray| tray.status = status).await;
                }
            }
        }
    })
}

// --- The icon ---------------------------------------------------------------

/// 3x5 digits, one row per item, the leftmost column in the high bit.
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

type Rgb = [u8; 3];
const ORANGE: Rgb = [0xe8, 0x6a, 0x10];
const WHITE: Rgb = [0xff, 0xff, 0xff];
/// Reads on both light and dark panels.
const GREY: Rgb = [0x8c, 0x95, 0x9f];

/// The colour at a point of a 22x22 icon, if any.
fn paint(x: f32, y: f32, status: &Status) -> Option<Rgb> {
    if status.problem.is_some() || status.count == 0 {
        let c = if status.problem.is_some() {
            ORANGE
        } else {
            GREY
        };
        return pull_request(x, y).then_some(c);
    }
    // A badge with the number: a panel shows the icon and no text.
    let (dx, dy) = ((x - 11.0).abs() - 6.0, (y - 11.0).abs() - 6.0);
    if dx.max(0.0).hypot(dy.max(0.0)) > 5.0 {
        return None;
    }
    let digits: Vec<usize> = match status.count {
        n @ 0..10 => vec![n],
        n => vec![n.min(99) / 10, n.min(99) % 10],
    };
    // Cells of 2.4 px: one digit is 7.2 wide and 12 high.
    let cell = 2.4;
    let columns = digits.len() * 4 - 1;
    let col = (x - (11.0 - columns as f32 * cell / 2.0)) / cell;
    let row = (y - (11.0 - 2.5 * cell)) / cell;
    let on = col >= 0.0 && row >= 0.0 && (col as usize) < columns && row < 5.0 && {
        let (col, row) = (col as usize, row as usize);
        col % 4 < 3 && DIGITS[digits[col / 4]][row] >> (2 - col % 4) & 1 == 1
    };
    Some(if on { WHITE } else { ORANGE })
}

/// The usual pull request mark: two branches, the right one joining.
fn pull_request(x: f32, y: f32) -> bool {
    let ring = |cx: f32, cy: f32| ((x - cx).hypot(y - cy) - 2.4).abs() <= 0.95;
    let bar = |cx: f32, from: f32, to: f32| (x - cx).abs() <= 0.95 && y >= from && y <= to;
    ring(5.5, 5.0)
        || ring(5.5, 17.0)
        || ring(16.5, 17.0)
        || bar(5.5, 7.4, 14.6)
        || bar(16.5, 5.5, 14.6)
        || ((y - 5.0).abs() <= 0.95 && (11.0..=17.4).contains(&x))
        // The arrow head on the joining line.
        || ((9.4..=12.6).contains(&x) && (y - 5.0).abs() <= (x - 9.4) * 1.05)
}

/// ARGB, big endian, antialiased by sampling each pixel 4x4 times.
fn icon(size: i32, status: &Status) -> Icon {
    const N: i32 = 4;
    let scale = 22.0 / size as f32;
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut sum = [0u32; 3];
            let mut hits = 0;
            for s in 0..N * N {
                let at = |p: i32, i: i32| (p as f32 + (i as f32 + 0.5) / N as f32) * scale;
                if let Some(c) = paint(at(px, s % N), at(py, s / N), status) {
                    hits += 1;
                    for (sum, c) in sum.iter_mut().zip(c) {
                        *sum += u32::from(c);
                    }
                }
            }
            data.push((hits * 255 / (N * N) as u32) as u8);
            data.extend(sum.map(|c| (c / hits.max(1)) as u8));
        }
    }
    Icon {
        width: size,
        height: size,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `#` for white, `o` for colour, `.` for nothing, one per 22x22 pixel.
    fn draw(status: &Status) -> Vec<String> {
        (0..22)
            .map(|y| {
                (0..22)
                    .map(|x| match paint(x as f32 + 0.5, y as f32 + 0.5, status) {
                        Some(WHITE) => '#',
                        Some(_) => 'o',
                        None => '.',
                    })
                    .collect()
            })
            .collect()
    }

    fn counting(count: usize) -> Status {
        Status {
            count,
            problem: None,
            ..Status::default()
        }
    }

    #[test]
    fn the_icon_tells_counts_apart() {
        let drawn: Vec<_> = (0..=99).map(|n| draw(&counting(n))).collect();
        for (n, d) in drawn.iter().enumerate() {
            assert!(!drawn[..n].contains(d), "{n} looks like a smaller number");
            // Digits stay inside the badge.
            assert!(d
                .iter()
                .all(|line| !line.starts_with('#') && !line.ends_with('#')));
        }
        assert_eq!(draw(&counting(1234)), drawn[99]);
    }

    #[test]
    fn a_problem_hides_a_count_that_may_be_old() {
        let status = Status {
            count: 3,
            problem: Some("切断".into()),
            ..Status::default()
        };
        assert!(!draw(&status).concat().contains('#'));
        assert_eq!(status.text(), "daemon: 切断");
        assert_eq!(counting(3).text(), "今やること 3 件");
    }

    #[test]
    fn icon_data_fills_the_size() {
        let i = icon(44, &counting(5));
        assert_eq!(i.data.len(), 44 * 44 * 4);
        assert_eq!(i.data[0], 0, "the corner is transparent");
    }

    /// A private session bus, gone when dropped.
    struct Bus(std::process::Child);

    impl Bus {
        /// `None` where there is no dbus-daemon.
        fn start() -> Option<(Bus, String)> {
            use std::io::BufRead;
            let mut child = std::process::Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()?;
            let out = child.stdout.take()?;
            let bus = Bus(child);
            let address = std::io::BufReader::new(out).lines().next()?.ok()?;
            Some((bus, address))
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A stand-in for the panel: reports the items that register.
    struct Panel(mpsc::UnboundedSender<String>);

    #[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
    impl Panel {
        fn register_status_notifier_item(&self, service: String) {
            let _ = self.0.send(service);
        }

        #[zbus(property)]
        fn is_status_notifier_host_registered(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn the_icon_reaches_a_panel_that_starts_later() {
        use iced::futures::StreamExt;
        let Some((_bus, address)) = Bus::start() else {
            eprintln!("skipped: no dbus-daemon");
            return;
        };
        // The only test here that uses the session bus.
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &address);
        let mut events = Box::pin(run());
        let mut next = async || {
            tokio::time::timeout(std::time::Duration::from_secs(5), events.next())
                .await
                .expect("nothing came")
                .unwrap()
        };
        let Event::Ready(states) = next().await else {
            panic!("not ready")
        };
        assert!(matches!(next().await, Event::Shown(false)), "no panel yet");

        let (tx, mut items) = mpsc::unbounded_channel();
        let panel = zbus::connection::Builder::address(address.as_str())
            .name("org.kde.StatusNotifierWatcher")
            .serve_at("/StatusNotifierWatcher", Panel(tx))
            .build()
            .await
            .unwrap();
        assert!(matches!(next().await, Event::Shown(true)));
        let item = items.recv().await.unwrap();

        let call = async |method: &str| {
            let to = Some("org.kde.StatusNotifierItem");
            let path = "/StatusNotifierItem";
            panel
                .call_method(Some(item.as_str()), path, to, method, &(0i32, 0i32))
                .await
                .unwrap()
        };
        call("Activate").await;
        assert!(matches!(next().await, Event::Clicked));
        drop(states);
    }
}
