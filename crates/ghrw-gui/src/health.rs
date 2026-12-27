//! How the daemon is doing, in the one word the footer shows, and which
//! controls make sense for it. The same rules as the macOS app's
//! `DaemonStatus.swift`, with systemd in place of launchd.

use chrono::{DateTime, Duration, Utc};

/// The connection to the daemon's socket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    Connecting,
    Connected,
    Down,
    /// Another protocol version, so another release of the daemon.
    Incompatible,
}

/// The systemd user service.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Service {
    /// Not asked yet, or no systemd here.
    #[default]
    Unavailable,
    NotInstalled,
    Stopped,
    Running,
}

/// A service command this app is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Start,
    Restart,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Connecting,
    Connected,
    /// Connected, but the last poll failed.
    FetchFailing,
    /// Connected, but no poll has finished for longer than one can take.
    Stalled,
    Disconnected,
    /// The service is there and switched off.
    Stopped,
    Incompatible,
    Starting,
    Restarting,
    Stopping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Busy,
    Warning,
    Bad,
    Off,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Connecting => "接続しています…",
            State::Connected => "接続中",
            State::FetchFailing => "取得に失敗",
            State::Stalled => "取得が止まっています",
            State::Disconnected => "切断",
            State::Stopped => "停止中",
            State::Incompatible => "版が違います",
            State::Starting => "起動しています…",
            State::Restarting => "再起動しています…",
            State::Stopping => "停止しています…",
        }
    }

    pub fn tone(self) -> Tone {
        match self {
            State::Connected => Tone::Good,
            State::Connecting | State::Starting | State::Restarting | State::Stopping => Tone::Busy,
            State::FetchFailing | State::Stalled | State::Incompatible => Tone::Warning,
            State::Disconnected => Tone::Bad,
            State::Stopped => Tone::Off,
        }
    }
}

/// Everything the state and the controls are decided from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub link: Link,
    pub service: Service,
    pub busy: Option<Command>,
    pub poll_failed: bool,
    /// The last poll that worked.
    pub polled_at: Option<DateTime<Utc>>,
    pub connected_at: Option<DateTime<Utc>>,
    /// Polls do not run while the computer sleeps.
    pub woke_at: Option<DateTime<Utc>>,
    /// Seconds between polls; 0 when unknown.
    pub interval: u64,
}

/// The longest one poll takes: each `gh` call gives up after a minute, and a
/// search is tried at up to three sizes.
const LONGEST_POLL: i64 = 300;
const DEFAULT_INTERVAL: i64 = 120;

impl Facts {
    pub fn state(&self, now: DateTime<Utc>) -> State {
        match self.busy {
            Some(Command::Start) => return State::Starting,
            Some(Command::Restart) => return State::Restarting,
            Some(Command::Stop) => return State::Stopping,
            None => {}
        }
        match self.link {
            Link::Connecting => State::Connecting,
            Link::Incompatible => State::Incompatible,
            Link::Down if self.service == Service::Stopped => State::Stopped,
            Link::Down => State::Disconnected,
            Link::Connected if self.poll_failed => State::FetchFailing,
            Link::Connected => {
                let since = self.polled_at.or(self.connected_at).max(self.woke_at);
                let interval = i64::try_from(self.interval)
                    .ok()
                    .filter(|i| *i > 0)
                    .unwrap_or(DEFAULT_INTERVAL);
                let limit = Duration::seconds(interval.saturating_add(LONGEST_POLL));
                match since {
                    Some(t) if now - t > limit => State::Stalled,
                    _ => State::Connected,
                }
            }
        }
    }

    fn has_daemon(&self) -> bool {
        matches!(self.link, Link::Connected | Link::Incompatible)
    }

    /// Someone started this daemon in a terminal; it is not ours to stop.
    pub fn is_foreign(&self) -> bool {
        self.has_daemon() && matches!(self.service, Service::NotInstalled | Service::Stopped)
    }

    /// Starting next to a running daemon would only fail: one socket.
    pub fn can_start(&self) -> bool {
        self.busy.is_none()
            && !self.has_daemon()
            && matches!(self.service, Service::NotInstalled | Service::Stopped)
    }

    /// Also when nothing answers: the service may hang.
    pub fn can_restart(&self) -> bool {
        self.busy.is_none() && self.service == Service::Running
    }

    pub fn can_stop(&self) -> bool {
        self.can_restart()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::parse_time;

    fn now() -> DateTime<Utc> {
        parse_time("2026-12-24T06:00:00Z").unwrap()
    }

    fn ago(minutes: i64) -> Option<DateTime<Utc>> {
        Some(now() - Duration::minutes(minutes))
    }

    fn connected() -> Facts {
        Facts {
            link: Link::Connected,
            service: Service::Running,
            connected_at: ago(60),
            polled_at: ago(2),
            interval: 120,
            ..Facts::default()
        }
    }

    #[test]
    fn connected_while_polls_keep_coming() {
        let mut f = connected();
        assert_eq!(f.state(now()), State::Connected);
        f.poll_failed = true;
        assert_eq!(f.state(now()), State::FetchFailing);
    }

    #[test]
    fn a_daemon_that_stopped_polling_is_stalled() {
        let mut f = connected();
        f.polled_at = ago(29 * 60);
        assert_eq!(f.state(now()), State::Stalled);
        assert!(f.can_restart());
        // Not when the computer slept through the polls.
        f.woke_at = ago(1);
        assert_eq!(f.state(now()), State::Connected);
        f.woke_at = None;
        // Nor with a long interval.
        f.polled_at = ago(20);
        f.interval = 1800;
        assert_eq!(f.state(now()), State::Connected);
    }

    #[test]
    fn the_first_poll_has_time_to_finish() {
        let mut f = connected();
        f.polled_at = None;
        f.connected_at = ago(3);
        assert_eq!(f.state(now()), State::Connected);
        f.connected_at = ago(10);
        assert_eq!(f.state(now()), State::Stalled);
    }

    #[test]
    fn down_tells_stopped_from_disconnected() {
        let down = |service| Facts {
            link: Link::Down,
            service,
            ..Facts::default()
        };
        assert_eq!(down(Service::Stopped).state(now()), State::Stopped);
        assert_eq!(down(Service::Running).state(now()), State::Disconnected);
        assert_eq!(
            down(Service::NotInstalled).state(now()),
            State::Disconnected
        );
        let mut f = down(Service::Running);
        f.busy = Some(Command::Restart);
        assert_eq!(f.state(now()), State::Restarting);
        assert!(!f.can_restart());
    }

    #[test]
    fn controls() {
        let own = connected();
        assert!(own.can_restart() && own.can_stop());
        assert!(!own.can_start() && !own.is_foreign());

        // Someone else's daemon is left alone, and ours cannot start beside it.
        let foreign = Facts {
            service: Service::Stopped,
            ..connected()
        };
        assert!(foreign.is_foreign());
        assert!(!foreign.can_start() && !foreign.can_restart() && !foreign.can_stop());

        let missing = Facts {
            link: Link::Down,
            service: Service::NotInstalled,
            ..Facts::default()
        };
        assert!(missing.can_start());

        // An older daemon left over from before an update can be restarted.
        let old = Facts {
            link: Link::Incompatible,
            ..connected()
        };
        assert!(old.can_restart());

        // Without systemd there is nothing to control.
        let none = Facts {
            link: Link::Down,
            ..Facts::default()
        };
        assert!(!none.can_start() && !none.can_restart());
    }
}
