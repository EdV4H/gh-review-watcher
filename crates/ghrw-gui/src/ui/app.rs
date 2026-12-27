//! The state of the window and what changes it. Drawing is in `view`.

use super::autostart;
use super::control::{self, Request};
use super::inline::{self, Editing, Part};
use super::link::{self, Target};
use super::service;
use super::tray::{self, APP_ID};
use crate::board::{parse_time, Board, Narrow, Shown, Tab, TimeFilter};
use crate::describe;
use crate::detail::RULE_REVIEW_DAYS;
use crate::draft::can_inline;
use crate::health::{Command, Facts, Link, Service, State};
use chrono::{DateTime, Utc};
use ghrw_core::platform;
use ghrw_core::rules::Policy;
use ghrw_proto::{ClientMsg, Pr, RuleTarget, ServerMsg, PROTOCOL_VERSION};
use iced::keyboard::{key::Named, Key, Modifiers};
use iced::mouse::ScrollDelta;
use iced::theme::Mode;
use iced::widget::{markdown, operation, selector, text_editor};
use iced::{system, window, Size, Subscription, Task, Theme};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

pub const LIST: &str = "list";
pub const SEARCH: &str = "search";

/// The id of the `i`th row's container.
pub fn row_id(i: usize) -> iced::widget::Id {
    format!("row-{i}").into()
}

/// Sleep shows as a gap between ticks.
const TICK: Duration = Duration::from_secs(30);
const TRAY_GRACE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub enum Message {
    Link(link::Event),
    Tray(tray::Event),
    Request(Request),
    /// The panel had its time to show the icon.
    TrayDue,
    Service(Service),
    Mode(Mode),
    Tick,

    WindowOpened(window::Id),
    WindowClosed(window::Id),
    WindowResized(Size),
    Focus(bool),

    Key(Key, Modifiers),
    /// Esc in the search field or an editor.
    FieldEscaped,
    Tab(Tab),
    Filter(TimeFilter),
    SummaryOnly(bool),
    Search(String),
    /// Enter in the search field.
    SearchDone,
    Author(Option<String>),
    Repo(Option<String>),
    ClearNarrow,
    Click(usize),
    /// Right click: the summary of any PR, also of ones that a click only
    /// opens elsewhere.
    Details(usize),
    Back,
    Files,
    Run(String),
    RuleTarget(RuleTarget),
    RulePolicy(Policy),
    AddRule,
    /// Open the inline comments of the PR that is shown.
    Inline,
    Pick(usize, bool),
    /// One of `draft::EVENTS`.
    Event(&'static str),
    Edit(Part, text_editor::Action),
    /// The wheel over an editor.
    Wheel(ScrollDelta),
    SendInline,
    OpenUrl(String),
    /// Where the highlighted row and the list are, to bring it into view.
    Reveal(Option<selector::Target>, Option<selector::Target>),
    RevealSelected,
    /// Nothing changed but what the widgets keep themselves.
    Draw,

    Refresh,
    Reconnect,
    Ask(Command),
    Confirmed(Command),
    Cancel,
    CommandDone(Command, Result<(), String>),
    OpenLog,
    Opened(Result<(), String>),
    Quit,
}

/// The one window, while it is open.
#[derive(Debug, Clone, Copy)]
struct Window {
    id: window::Id,
    focused: bool,
    unfocused_at: Option<Instant>,
}

/// The PR whose summary is open.
pub struct Detail {
    repo: String,
    number: u64,
    /// The description `items` was made from.
    body: String,
    pub items: Vec<markdown::Item>,
    pub show_files: bool,
    pub rule_target: Option<RuleTarget>,
    pub rule_policy: Option<Policy>,
    /// Its inline comments are open.
    pub inline: bool,
}

impl Detail {
    fn of(pr: &Pr) -> Self {
        let mut detail = Detail {
            repo: pr.repo.clone(),
            number: pr.number,
            body: String::new(),
            items: vec![],
            show_files: false,
            rule_target: None,
            rule_policy: None,
            inline: false,
        };
        detail.read_body(pr);
        detail
    }

    fn is_of(&self, pr: &Pr) -> bool {
        self.number == pr.number && self.repo == pr.repo
    }

    fn read_body(&mut self, pr: &Pr) {
        let body = pr.about.as_ref().map_or("", |a| a.body.as_str());
        if body != self.body {
            self.body = body.to_string();
            self.items = markdown::parse(&describe::prepare(body)).collect();
        }
    }
}

pub struct App {
    socket: PathBuf,
    attempt: u64,
    requests: Option<UnboundedSender<ClientMsg>>,
    window: Option<Window>,
    size: Size,
    tray: Option<UnboundedSender<tray::Status>>,
    tray_shown: bool,
    tray_status: tray::Status,
    /// Whether the tray icon starts at login.
    at_login: bool,
    last_tick: DateTime<Utc>,

    mode: Mode,

    pub now: DateTime<Utc>,
    pub board: Board,
    pub shown: Shown,
    pub selected: usize,
    pub detail: Option<Detail>,
    /// Inline comments being written, by PR. They stay until quitting.
    drafts: HashMap<(String, u64), Editing>,
    pub facts: Facts,
    /// The daemon's protocol version, when it is another one.
    pub other_version: Option<u32>,
    pub poll_error: Option<String>,
    /// The answer to the last request.
    pub notice: Option<String>,
    pub refreshing: bool,
    /// Waiting for a yes, because something is running.
    pub confirm: Option<Command>,
}

impl App {
    fn new(socket: PathBuf) -> Self {
        App {
            socket,
            attempt: 0,
            requests: None,
            window: None,
            size: Size::new(760.0, 640.0),
            tray: None,
            tray_shown: false,
            tray_status: tray::Status::default(),
            at_login: false,
            last_tick: Utc::now(),
            mode: Mode::None,
            now: Utc::now(),
            board: Board::default(),
            shown: Shown::default(),
            selected: 0,
            detail: None,
            drafts: HashMap::new(),
            facts: Facts::default(),
            other_version: None,
            poll_error: None,
            notice: None,
            refreshing: false,
            confirm: None,
        }
    }

    pub fn state(&self) -> State {
        self.facts.state(self.now)
    }

    pub fn rows(&self) -> Vec<&Pr> {
        self.board.rows(&self.shown, self.now)
    }

    /// The PR whose summary is open, as in the latest snapshot.
    pub fn detail_pr(&self) -> Option<(&Detail, &Pr)> {
        let detail = self.detail.as_ref()?;
        let pr = self.board.prs.iter().find(|pr| detail.is_of(pr))?;
        Some((detail, pr))
    }

    /// The inline comments, while they are open.
    pub fn editing(&self) -> Option<&Editing> {
        let detail = self.detail.as_ref().filter(|d| d.inline)?;
        self.drafts.get(&(detail.repo.clone(), detail.number))
    }

    fn editing_mut(&mut self) -> Option<&mut Editing> {
        let detail = self.detail.as_ref().filter(|d| d.inline)?;
        self.drafts.get_mut(&(detail.repo.clone(), detail.number))
    }

    pub fn theme(&self) -> Theme {
        match self.mode {
            Mode::Dark => Theme::Dark,
            Mode::Light | Mode::None => Theme::Light,
        }
    }

    fn row_count(&self) -> usize {
        self.board.count(self.shown.tab, &self.shown, self.now)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        self.now = Utc::now();
        let task = self.handle(message);
        self.facts.poll_failed = self.poll_error.is_some();
        self.facts.polled_at = parse_time(&self.board.polled_at);
        self.facts.interval = self.board.interval;
        self.selected = self.selected.min(self.row_count().saturating_sub(1));
        self.update_tray();
        task
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Link(event) => return self.linked(event),
            Message::Tray(event) => return self.tray_event(event),
            Message::Request(Request::Show) => return self.present(),
            Message::Request(Request::Toggle) => return self.toggle(),
            Message::Request(Request::Nothing) => {}
            // Started for the tray, and there is none: do not stay unseen.
            Message::TrayDue => {
                if !self.tray_shown && self.window.is_none() {
                    return self.present();
                }
            }
            Message::Service(service) => self.facts.service = service,
            Message::Mode(mode) => self.mode = mode,
            Message::Tick => {
                if (self.now - self.last_tick).num_seconds() > 3 * TICK.as_secs() as i64 {
                    self.facts.woke_at = Some(self.now);
                }
                self.last_tick = self.now;
                return ask_service();
            }

            Message::WindowOpened(id) => return window::gain_focus(id),
            Message::WindowClosed(id) => {
                if self.window.is_some_and(|w| w.id == id) {
                    self.window = None;
                    // Without the icon there would be no way back in.
                    if !self.tray_shown {
                        return self.quit();
                    }
                }
            }
            Message::WindowResized(size) => self.size = size,
            Message::Focus(focused) => {
                if let Some(w) = &mut self.window {
                    w.focused = focused;
                    w.unfocused_at = (!focused).then(Instant::now);
                }
            }

            Message::Key(key, modifiers) => return self.key(key, modifiers),
            // An editor only loses the focus.
            Message::FieldEscaped if self.detail.is_some() => {}
            Message::FieldEscaped => self.narrow(|n| n.text.clear()),
            Message::Tab(tab) => {
                self.shown.tab = tab;
                return self.back_to_top();
            }
            Message::Filter(filter) => {
                self.shown.filter = filter;
                return self.back_to_top();
            }
            Message::SummaryOnly(on) => {
                self.shown.summary_only = on;
                return self.back_to_top();
            }
            Message::Search(text) => {
                self.narrow(|n| n.text = text);
                return to_top();
            }
            // Focusing something else gives j/k back to the list.
            Message::SearchDone => return drawn(operation::focus(LIST)),
            Message::Author(author) => self.narrow(|n| n.author = author),
            Message::Repo(repo) => self.narrow(|n| n.repo = repo),
            Message::ClearNarrow => self.narrow(|n| *n = Narrow::default()),
            Message::Click(i) => {
                self.selected = i;
                return self.activate();
            }
            Message::Details(i) => {
                self.selected = i;
                self.open_detail();
            }
            Message::Back => return self.back(),
            Message::Files => {
                if let Some(d) = &mut self.detail {
                    d.show_files = !d.show_files;
                }
            }
            Message::Run(action) => {
                if let Some(d) = &self.detail {
                    self.send(ClientMsg::RunAction {
                        repo: d.repo.clone(),
                        number: d.number,
                        action,
                    });
                }
            }
            Message::RuleTarget(target) => {
                if let Some(d) = &mut self.detail {
                    d.rule_target = Some(target);
                }
            }
            Message::RulePolicy(policy) => {
                if let Some(d) = &mut self.detail {
                    d.rule_policy = Some(policy);
                }
            }
            Message::AddRule => self.add_rule(),
            Message::Inline => self.open_inline(),
            Message::Pick(i, on) => {
                if let Some(picked) = self.editing_mut().and_then(|e| e.draft.picked.get_mut(i)) {
                    *picked = on;
                }
            }
            Message::Event(event) => {
                if let Some(e) = self.editing_mut() {
                    e.draft.event = event;
                }
            }
            Message::Edit(part, action) => {
                if let Some(e) = self.editing_mut() {
                    e.edit(part, action);
                }
            }
            Message::Wheel(delta) => {
                // As far as a scrollable goes.
                let y = match delta {
                    ScrollDelta::Lines { y, .. } => y * 60.0,
                    ScrollDelta::Pixels { y, .. } => y,
                };
                let by = operation::AbsoluteOffset { x: 0.0, y: -y };
                return drawn(operation::scroll_by(inline::PAGE, by));
            }
            Message::SendInline => self.send_inline(),
            Message::OpenUrl(url) => return open(url),
            Message::Reveal(Some(row), Some(list)) => return scroll_into_view(&row, &list),
            Message::RevealSelected => return self.reveal(),
            Message::Reveal(..) | Message::Draw => {}

            Message::Refresh => {
                self.refreshing = self.send(ClientMsg::Refresh);
            }
            Message::Reconnect => self.reconnect(),
            Message::Ask(command) => {
                let cuts_off = command != Command::Start && self.is_working();
                if !cuts_off {
                    return self.command(command, false);
                }
                self.confirm = Some(command);
            }
            Message::Confirmed(command) => return self.command(command, true),
            Message::Cancel => self.confirm = None,
            Message::CommandDone(command, result) => {
                self.facts.busy = None;
                self.notice = Some(match (result, command) {
                    (Err(e), _) => e,
                    (Ok(()), Command::Start) => "daemon を起動しました".to_string(),
                    (Ok(()), Command::Restart) => "daemon を再起動しました".to_string(),
                    (Ok(()), Command::Stop) => "daemon を止めました".to_string(),
                });
                self.reconnect();
                return ask_service();
            }
            Message::OpenLog => {
                let path = ghrw_core::log::log_path();
                return background(move || {
                    std::process::Command::new("xdg-open")
                        .arg(&path)
                        .spawn()
                        .map(drop)
                        .map_err(|e| format!("{} を開けませんでした: {e}", path.display()))
                });
            }
            Message::Opened(result) => {
                if let Err(e) = result {
                    self.notice = Some(e);
                }
            }
            Message::Quit => return self.quit(),
        }
        Task::none()
    }

    // --- The daemon ---

    fn linked(&mut self, event: link::Event) -> Task<Message> {
        match event {
            link::Event::Up(tx) => self.requests = Some(tx),
            link::Event::Down => {
                self.requests = None;
                self.refreshing = false;
                if self.facts.link != Link::Incompatible {
                    self.facts.link = Link::Down;
                }
                return ask_service();
            }
            link::Event::Msg(msg) => return self.received(*msg),
        }
        Task::none()
    }

    fn received(&mut self, msg: ServerMsg) -> Task<Message> {
        match msg {
            ServerMsg::Hello { version, .. } => {
                // What the previous daemon said about its polls is over.
                self.poll_error = None;
                self.board.polled_at.clear();
                self.facts.connected_at = Some(self.now);
                self.other_version = (version != PROTOCOL_VERSION).then_some(version);
                self.facts.link = if self.other_version.is_some() {
                    self.requests = None;
                    Link::Incompatible
                } else {
                    Link::Connected
                };
                return ask_service();
            }
            _ if self.other_version.is_some() => {}
            ServerMsg::Snapshot {
                prs,
                warnings,
                auto_actions,
                polled_at,
                has_on_select,
                has_submit_review,
                interval,
                ..
            } => {
                self.board = Board {
                    prs,
                    warnings,
                    auto_actions,
                    polled_at,
                    has_on_select,
                    has_submit_review,
                    interval,
                };
                self.poll_error = None;
                self.refreshing = false;
                self.follow_detail();
            }
            ServerMsg::PollError { message } => {
                self.poll_error = Some(message);
                self.refreshing = false;
            }
            ServerMsg::Ack { ok, message } => {
                if ok {
                    // The screen shows what runs; only a new rule answers
                    // with something else, its id.
                    let shown = message == "refreshing" || message.starts_with("started ");
                    self.notice =
                        (!shown).then(|| format!("ルール {message} を rules.toml に追加しました"));
                } else {
                    self.notice = Some(format!("失敗: {message}"));
                    self.refreshing = false;
                }
            }
            // The daemon shows the notifications.
            ServerMsg::Event { .. } => {}
        }
        Task::none()
    }

    /// False when there is no daemon to send it to.
    fn send(&mut self, msg: ClientMsg) -> bool {
        let sent = self.requests.as_ref().is_some_and(|r| r.send(msg).is_ok());
        if !sent {
            self.notice = Some("daemon につながっていません".to_string());
        }
        sent
    }

    fn reconnect(&mut self) {
        self.attempt += 1;
        self.requests = None;
        self.other_version = None;
        self.facts.link = Link::Connecting;
    }

    /// Something would be cut off by stopping the daemon.
    fn is_working(&self) -> bool {
        self.board.prs.iter().any(|pr| {
            !pr.running.is_empty() || pr.verdict.as_ref().is_some_and(|v| v.state == "reviewing")
        })
    }

    fn command(&mut self, command: Command, force: bool) -> Task<Message> {
        self.confirm = None;
        if self.facts.busy.is_some() {
            return Task::none();
        }
        self.facts.busy = Some(command);
        self.notice = None;
        Task::perform(
            service::run(command, self.facts.service, force),
            move |result| Message::CommandDone(command, result),
        )
    }

    // --- The window and the tray ---

    /// Ending takes a second; a start in that time must not find this one.
    fn quit(&self) -> Task<Message> {
        let _ = std::fs::remove_file(self.socket.with_file_name("gui.sock"));
        iced::exit()
    }

    /// Bring the window to the front. Wayland does not let a program raise
    /// its window by itself, but a new one opens in front.
    fn present(&mut self) -> Task<Message> {
        let close = match self.window.take() {
            Some(w) if w.focused => {
                self.window = Some(w);
                return Task::none();
            }
            Some(w) => window::close(w.id),
            None => Task::none(),
        };
        let (id, open) = window::open(window::Settings {
            size: self.size,
            min_size: Some(Size::new(480.0, 320.0)),
            platform_specific: window::settings::PlatformSpecific {
                application_id: APP_ID.to_string(),
                ..Default::default()
            },
            ..window::Settings::default()
        });
        self.window = Some(Window {
            id,
            focused: true,
            unfocused_at: None,
        });
        close.chain(open.map(Message::WindowOpened))
    }

    /// Close the window if it is in front, else bring it there.
    fn toggle(&mut self) -> Task<Message> {
        let Some(w) = self.window else {
            return self.present();
        };
        // Clicking the panel may take the focus just before the click counts.
        let in_front = w.focused
            || w.unfocused_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(400));
        if in_front {
            window::close(w.id)
        } else {
            self.present()
        }
    }

    fn tray_event(&mut self, event: tray::Event) -> Task<Message> {
        match event {
            tray::Event::Ready(tx) => {
                let _ = tx.send(self.tray_status.clone());
                self.tray = Some(tx);
                self.tray_shown = true;
            }
            tray::Event::Shown(shown) => {
                self.tray_shown = shown;
                if !shown && self.window.is_none() {
                    // At login the panel may only be late.
                    return Task::perform(tokio::time::sleep(TRAY_GRACE), |()| Message::TrayDue);
                }
            }
            tray::Event::Clicked => return self.toggle(),
            tray::Event::Refresh => return self.handle(Message::Refresh),
            tray::Event::AtLogin(on) => {
                if let Err(e) = autostart::set(on) {
                    self.notice = Some(e);
                }
                self.at_login = autostart::is_on();
            }
            tray::Event::Quit => return self.quit(),
        }
        Task::none()
    }

    fn update_tray(&mut self) {
        let state = self.state();
        let status = tray::Status {
            count: self.board.needs_me(),
            problem: match state {
                // Nothing to worry about before the first answer.
                State::Connected | State::Connecting => None,
                _ => Some(state.label().to_string()),
            },
            at_login: self.at_login,
        };
        if status != self.tray_status {
            if let Some(tray) = &self.tray {
                let _ = tray.send(status.clone());
            }
            self.tray_status = status;
        }
    }

    // --- The list ---

    fn narrow(&mut self, change: impl FnOnce(&mut Narrow)) {
        change(&mut self.shown.narrow);
        self.selected = 0;
    }

    fn back_to_top(&mut self) -> Task<Message> {
        self.selected = 0;
        to_top()
    }

    /// The same keys as the TUI and the macOS app.
    fn key(&mut self, key: Key, modifiers: Modifiers) -> Task<Message> {
        if modifiers.control() || modifiers.alt() || modifiers.logo() {
            return Task::none();
        }
        // The letters are for the texts there.
        if self.editing().is_some() {
            return match key {
                Key::Named(Named::Escape) if self.confirm.is_some() => self.handle(Message::Cancel),
                Key::Named(Named::Escape) => self.back(),
                _ => Task::none(),
            };
        }
        if self.detail.is_some() {
            return match key.as_ref() {
                Key::Named(Named::Escape) if self.confirm.is_some() => self.handle(Message::Cancel),
                Key::Named(Named::Escape | Named::Backspace | Named::Space) => self.back(),
                Key::Character("o") => self.on_select(),
                Key::Character("r") => self.handle(Message::Refresh),
                _ => Task::none(),
            };
        }
        match key.as_ref() {
            Key::Character("j") | Key::Named(Named::ArrowDown) => self.move_selection(1),
            Key::Character("k") | Key::Named(Named::ArrowUp) => self.move_selection(-1),
            Key::Named(Named::Enter) => self.activate(),
            Key::Named(Named::Space) => {
                self.open_detail();
                Task::none()
            }
            Key::Character("o") => self.on_select(),
            Key::Character("1") => self.handle(Message::Tab(Tab::Today)),
            Key::Character("2") => self.handle(Message::Tab(Tab::Review)),
            Key::Character("3") => self.handle(Message::Tab(Tab::Mine)),
            Key::Character("4") => self.handle(Message::Tab(Tab::Auto)),
            Key::Named(Named::Tab) => self.handle(Message::Filter(self.shown.filter.next())),
            Key::Character("s") => self.handle(Message::SummaryOnly(!self.shown.summary_only)),
            Key::Character("r") => self.handle(Message::Refresh),
            Key::Character("/") => drawn(operation::focus(SEARCH)),
            Key::Named(Named::Escape) if self.confirm.is_some() => self.handle(Message::Cancel),
            Key::Named(Named::Escape) => self.handle(Message::ClearNarrow),
            _ => Task::none(),
        }
    }

    fn move_selection(&mut self, by: isize) -> Task<Message> {
        let last = self.row_count().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(by).min(last);
        self.reveal()
    }

    /// Scroll to the highlighted row.
    fn reveal(&self) -> Task<Message> {
        selector::find(selector::id(row_id(self.selected))).then(|row| {
            selector::find(selector::id(LIST)).map(move |list| Message::Reveal(row.clone(), list))
        })
    }

    /// Enter or a click: the PR's summary. Assigned PRs have none, so they
    /// get `[on_select]` instead.
    fn activate(&mut self) -> Task<Message> {
        if self.shown.tab == Tab::Auto {
            let rows = self.board.auto_rows(&self.shown.narrow);
            let Some(a) = rows.get(self.selected) else {
                return Task::none();
            };
            return open(format!("https://github.com/{}/pull/{}", a.repo, a.number));
        }
        if self.selected_pr().is_some_and(|pr| pr.kind == "assigned") {
            return self.on_select();
        }
        self.open_detail();
        Task::none()
    }

    /// The highlighted PR; none in the history.
    fn selected_pr(&self) -> Option<Pr> {
        self.rows().get(self.selected).map(|pr| (*pr).clone())
    }

    /// `o`: `[on_select]` when the daemon has one, else open the PR in the
    /// browser.
    fn on_select(&mut self) -> Task<Message> {
        let pr = match self.detail_pr() {
            Some((_, pr)) => Some(pr.clone()),
            None => self.selected_pr(),
        };
        let Some(pr) = pr else {
            return Task::none();
        };
        if !self.board.has_on_select {
            return open(pr.url);
        }
        self.send(ClientMsg::Select {
            repo: pr.repo,
            number: pr.number,
        });
        Task::none()
    }

    // --- The summary ---

    fn open_detail(&mut self) {
        self.detail = self.selected_pr().as_ref().map(Detail::of);
    }

    fn open_inline(&mut self) {
        let Some((_, pr)) = self.detail_pr() else {
            return;
        };
        if !can_inline(pr, self.board.has_submit_review) {
            return;
        }
        let pr = pr.clone();
        self.keep_draft(&pr);
    }

    /// Show the draft that belongs to the PR's verdict; a new verdict starts
    /// a new one, and without findings there is none.
    fn keep_draft(&mut self, pr: &Pr) {
        let found = pr.verdict.as_ref().filter(|v| !v.findings.is_empty());
        if let Some(v) = found {
            let key = (pr.repo.clone(), pr.number);
            if !self.drafts.get(&key).is_some_and(|e| e.is_of(v)) {
                self.drafts.insert(key, Editing::of(v));
            }
        }
        if let Some(d) = &mut self.detail {
            d.inline = found.is_some();
        }
    }

    /// The draft stays, in case sending fails.
    fn send_inline(&mut self) {
        let (Some((_, pr)), Some(editing)) = (self.detail_pr(), self.editing()) else {
            return;
        };
        let review = editing.review();
        if !inline::can_send(pr, &review) {
            return;
        }
        let msg = ClientMsg::SubmitReview {
            repo: pr.repo.clone(),
            number: pr.number,
            review,
        };
        if self.send(msg) {
            if let Some(d) = &mut self.detail {
                d.inline = false;
            }
        }
    }

    /// From the inline comments to the summary, from there to the list, with
    /// the PR that was open in view. It may have moved.
    fn back(&mut self) -> Task<Message> {
        if let Some(d) = self.detail.as_mut().filter(|d| d.inline) {
            d.inline = false;
            return Task::none();
        }
        let Some(detail) = self.detail.take() else {
            return Task::none();
        };
        if let Some(i) = self.rows().iter().position(|pr| detail.is_of(pr)) {
            self.selected = i;
        }
        // The list is only drawn again after this.
        Task::done(Message::RevealSelected)
    }

    /// After a new snapshot: the PR may have a new description, or have left
    /// the lists (merged, closed).
    fn follow_detail(&mut self) {
        let Some(mut detail) = self.detail.take() else {
            return;
        };
        if let Some(pr) = self.board.prs.iter().find(|pr| detail.is_of(pr)) {
            let pr = pr.clone();
            detail.read_body(&pr);
            let inline = detail.inline;
            self.detail = Some(detail);
            if inline {
                self.keep_draft(&pr);
            }
        }
    }

    fn add_rule(&mut self) {
        let Some(d) = &mut self.detail else {
            return;
        };
        let (Some(target), Some(policy)) = (d.rule_target.clone(), d.rule_policy) else {
            return;
        };
        (d.rule_target, d.rule_policy) = (None, None);
        let review_by =
            chrono::Local::now().date_naive() + chrono::Duration::days(RULE_REVIEW_DAYS);
        self.send(ClientMsg::AddRule {
            target,
            policy: policy.id().to_string(),
            review_by: Some(review_by.format("%Y-%m-%d").to_string()),
        });
    }
}

/// iced draws after a message, but not after an operation on a widget.
fn drawn(operation: Task<Message>) -> Task<Message> {
    operation.chain(Task::done(Message::Draw))
}

fn to_top() -> Task<Message> {
    drawn(operation::snap_to(LIST, operation::RelativeOffset::START))
}

/// How far to scroll so that `row` is wholly visible, if it is not.
fn scroll_offset(row: (f32, f32), view: (f32, f32)) -> Option<f32> {
    let (top, height) = row;
    let (scrolled, view_height) = view;
    if top < scrolled {
        Some(top)
    } else if top + height > scrolled + view_height {
        Some(top + height - view_height)
    } else {
        None
    }
}

fn scroll_into_view(row: &selector::Target, list: &selector::Target) -> Task<Message> {
    let selector::Target::Scrollable {
        bounds,
        translation,
        ..
    } = list
    else {
        return Task::none();
    };
    let r = row.bounds();
    match scroll_offset((r.y - bounds.y, r.height), (translation.y, bounds.height)) {
        Some(y) => drawn(operation::scroll_to(
            LIST,
            operation::AbsoluteOffset {
                x: None,
                y: Some(y),
            },
        )),
        None => Task::none(),
    }
}

fn ask_service() -> Task<Message> {
    Task::perform(service::query(), Message::Service)
}

/// The browser's launcher can take a while.
fn background(f: impl FnOnce() -> Result<(), String> + Send + 'static) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(f)
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::Opened,
    )
}

fn open(url: String) -> Task<Message> {
    background(move || platform::open_url(&url))
}

fn on_event(
    event: iced::Event,
    status: iced::event::Status,
    _window: window::Id,
) -> Option<Message> {
    use iced::keyboard::Event::KeyPressed;
    let captured = status == iced::event::Status::Captured;
    match event {
        iced::Event::Keyboard(KeyPressed { key, modifiers, .. }) => match key {
            Key::Named(Named::Escape) if captured => Some(Message::FieldEscaped),
            // Typed into a field.
            _ if captured => None,
            key => Some(Message::Key(key, modifiers)),
        },
        iced::Event::Window(window::Event::Focused) => Some(Message::Focus(true)),
        iced::Event::Window(window::Event::Unfocused) => Some(Message::Focus(false)),
        iced::Event::Window(window::Event::Resized(size)) => Some(Message::WindowResized(size)),
        _ => None,
    }
}

fn subscription(app: &App) -> Subscription<Message> {
    let target = Target {
        path: app.socket.clone(),
        attempt: app.attempt,
    };
    Subscription::batch([
        Subscription::run_with(target, link::connect).map(Message::Link),
        Subscription::run(tray::run).map(Message::Tray),
        Subscription::run(control::requests).map(Message::Request),
        iced::time::every(TICK).map(|_| Message::Tick),
        window::close_events().map(Message::WindowClosed),
        system::theme_changes().map(Message::Mode),
        iced::event::listen_with(on_event),
    ])
}

/// Until the user quits.
pub fn run(socket: PathBuf, show: bool) -> iced::Result {
    let boot = move || {
        let mut app = App::new(socket.clone());
        app.at_login = autostart::is_on();
        let open = if show { app.present() } else { Task::none() };
        let mode = system::theme().map(Message::Mode);
        (app, Task::batch([open, mode, ask_service()]))
    };
    iced::daemon(boot, App::update, super::view::view)
        .title(|app: &App, _| match app.board.needs_me() {
            0 => "gh-review-watcher".to_string(),
            n => format!("({n}) gh-review-watcher"),
        })
        .theme(|app: &App, _| app.theme())
        .subscription(subscription)
        .default_font(iced::Font::with_name("Noto Sans CJK JP"))
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    fn pr(number: u64, kind: &str) -> Pr {
        Pr {
            repo: "acme/web".into(),
            number,
            title: format!("PR {number}"),
            author: if number.is_multiple_of(2) {
                "alice"
            } else {
                "bob"
            }
            .into(),
            kind: kind.into(),
            status: Some("new".into()),
            needs_me: kind == "review",
            updated_at: format!("2026-12-20T00:00:{:02}Z", 59 - number),
            ..Pr::default()
        }
    }

    fn snapshot(prs: Vec<Pr>, has_on_select: bool) -> ServerMsg {
        ServerMsg::Snapshot {
            prs,
            warnings: vec![],
            auto_actions: vec![],
            polled_at: Utc::now().to_rfc3339(),
            actions: vec![],
            has_on_select,
            has_submit_review: false,
            interval: 120,
        }
    }

    fn receive(app: &mut App, msg: ServerMsg) {
        let _ = app.update(Message::Link(link::Event::Msg(Box::new(msg))));
    }

    /// Connected, with three review requests and one own PR.
    fn connected() -> (App, UnboundedReceiver<ClientMsg>) {
        let mut app = App::new("/nowhere".into());
        let (tx, rx) = unbounded_channel();
        let _ = app.update(Message::Link(link::Event::Up(tx)));
        receive(
            &mut app,
            ServerMsg::Hello {
                version: PROTOCOL_VERSION,
                pid: 1,
            },
        );
        let prs = vec![
            pr(1, "review"),
            pr(2, "review"),
            pr(3, "review"),
            pr(4, "mine"),
        ];
        receive(&mut app, snapshot(prs, true));
        (app, rx)
    }

    fn press(app: &mut App, key: &str) {
        let key = match key {
            "Enter" => Key::Named(Named::Enter),
            "Escape" => Key::Named(Named::Escape),
            "Tab" => Key::Named(Named::Tab),
            "Space" => Key::Named(Named::Space),
            c => Key::Character(c.into()),
        };
        let _ = app.update(Message::Key(key, Modifiers::empty()));
    }

    #[test]
    fn keys_move_and_select() {
        let (mut app, mut sent) = connected();
        press(&mut app, "k");
        assert_eq!(app.selected, 0);
        for _ in 0..5 {
            press(&mut app, "j");
        }
        assert_eq!(app.selected, 2, "stops at the last row");
        press(&mut app, "o");
        assert_eq!(
            sent.try_recv().unwrap(),
            ClientMsg::Select {
                repo: "acme/web".into(),
                number: 3
            }
        );
        press(&mut app, "3");
        assert_eq!((app.shown.tab, app.selected), (Tab::Mine, 0));
        press(&mut app, "Tab");
        assert_eq!(app.shown.filter, TimeFilter::Day);
        press(&mut app, "r");
        assert_eq!(sent.try_recv().unwrap(), ClientMsg::Refresh);
        assert!(app.refreshing);
    }

    #[test]
    fn the_summary_opens_acts_and_closes() {
        let (mut app, mut sent) = connected();
        press(&mut app, "j");
        press(&mut app, "Enter");
        assert_eq!(app.detail_pr().unwrap().1.number, 2);
        // List keys do nothing here.
        press(&mut app, "j");
        press(&mut app, "3");
        assert_eq!((app.shown.tab, app.selected), (Tab::Today, 1));
        let _ = app.update(Message::Run("Approve".into()));
        assert_eq!(
            sent.try_recv().unwrap(),
            ClientMsg::RunAction {
                repo: "acme/web".into(),
                number: 2,
                action: "Approve".into()
            }
        );
        press(&mut app, "o");
        assert!(matches!(
            sent.try_recv().unwrap(),
            ClientMsg::Select { number: 2, .. }
        ));
        press(&mut app, "Escape");
        assert!(app.detail.is_none());
        press(&mut app, "Space");
        assert!(app.detail.is_some());
        press(&mut app, "Space");
        assert!(app.detail.is_none());
    }

    #[test]
    fn the_summary_follows_its_pr() {
        let (mut app, _sent) = connected();
        press(&mut app, "Enter");
        let mut moved = pr(1, "review");
        moved.needs_me = false;
        moved.about = Some(ghrw_proto::About {
            body: "## 背景\n\n本文".into(),
            ..Default::default()
        });
        receive(&mut app, snapshot(vec![pr(2, "review"), moved], true));
        let (detail, shown) = app.detail_pr().unwrap();
        assert_eq!((shown.number, detail.items.len()), (1, 2));
        // It left this tab, so the selection only stays in range.
        press(&mut app, "Escape");
        assert_eq!(app.selected, 0);

        press(&mut app, "Enter");
        receive(&mut app, snapshot(vec![pr(1, "review")], true));
        assert!(app.detail.is_none(), "PR 2 was merged");
    }

    #[test]
    fn assigned_prs_go_to_on_select() {
        let (mut app, mut sent) = connected();
        receive(&mut app, snapshot(vec![pr(9, "assigned")], true));
        press(&mut app, "2");
        press(&mut app, "Enter");
        assert!(app.detail.is_none());
        assert!(matches!(
            sent.try_recv().unwrap(),
            ClientMsg::Select { number: 9, .. }
        ));
        let _ = app.update(Message::Details(0));
        assert!(app.detail.is_some());
    }

    fn finding(severity: &str, line: u32) -> ghrw_proto::Finding {
        ghrw_proto::Finding {
            severity: severity.into(),
            title: "題".into(),
            path: "a.rs".into(),
            line_start: line,
            ..Default::default()
        }
    }

    fn reviewed(sha: &str) -> ServerMsg {
        let mut pr = pr(1, "review");
        pr.head_sha = sha.into();
        pr.verdict = Some(ghrw_proto::Verdict {
            state: "done".into(),
            reviewed_sha: sha.into(),
            must: 1,
            findings: vec![finding("must", 1), finding("nit", 2)],
            ..Default::default()
        });
        let mut msg = snapshot(vec![pr], true);
        if let ServerMsg::Snapshot {
            has_submit_review, ..
        } = &mut msg
        {
            *has_submit_review = true;
        }
        msg
    }

    #[test]
    fn inline_comments_are_edited_and_sent() {
        let (mut app, mut sent) = connected();
        receive(&mut app, reviewed("h"));
        press(&mut app, "Enter");
        let _ = app.update(Message::Inline);
        let _ = app.update(Message::Pick(1, true));
        let _ = app.update(Message::Event("COMMENT"));
        let typed = text_editor::Action::Edit(text_editor::Edit::Insert('あ'));
        let _ = app.update(Message::Edit(Part::Comment(1), typed.clone()));
        let _ = app.update(Message::Edit(Part::Body, typed));
        // Letters and Space are not commands here, and nothing is lost by
        // going back or by a new snapshot.
        press(&mut app, "o");
        press(&mut app, "Space");
        let _ = app.update(Message::FieldEscaped);
        assert!(app.editing().is_some());
        press(&mut app, "Escape");
        assert!(app.editing().is_none() && app.detail.is_some());
        let _ = app.update(Message::Inline);
        receive(&mut app, reviewed("h"));
        let _ = app.update(Message::SendInline);
        let ClientMsg::SubmitReview { number, review, .. } = sent.try_recv().unwrap() else {
            panic!("no review")
        };
        assert_eq!((number, review.sha.as_str()), (1, "h"));
        assert_eq!(review.event, "COMMENT");
        assert_eq!(review.body.trim(), "あ");
        assert_eq!(review.comments.len(), 2);
        assert!(review.comments[1].body.starts_with("あ"));
        assert!(app.editing().is_none());
        assert!(sent.try_recv().is_err());
        // Still there if it failed.
        let _ = app.update(Message::Inline);
        assert!(app.editing().unwrap().draft.is_picked(1));
    }

    #[test]
    fn a_new_verdict_starts_a_new_draft() {
        let (mut app, _sent) = connected();
        receive(&mut app, reviewed("h"));
        press(&mut app, "Enter");
        let _ = app.update(Message::Inline);
        let _ = app.update(Message::Pick(0, false));
        receive(&mut app, reviewed("h2"));
        assert_eq!(app.editing().unwrap().draft.sha, "h2");
        assert!(app.editing().unwrap().draft.is_picked(0));
        receive(&mut app, snapshot(vec![pr(1, "review")], true));
        assert!(app.editing().is_none() && app.detail.is_some());
        let _ = app.update(Message::Inline);
        assert!(app.editing().is_none(), "nothing to send");
    }

    #[test]
    fn a_rule_needs_a_target_and_a_policy() {
        let (mut app, mut sent) = connected();
        press(&mut app, "Enter");
        let _ = app.update(Message::RuleTarget(RuleTarget::Author("bob".into())));
        let _ = app.update(Message::AddRule);
        assert!(sent.try_recv().is_err());
        let _ = app.update(Message::RuleTarget(RuleTarget::Author("bob".into())));
        let _ = app.update(Message::RulePolicy(Policy::CommentOnly));
        let _ = app.update(Message::AddRule);
        let ClientMsg::AddRule {
            policy, review_by, ..
        } = sent.try_recv().unwrap()
        else {
            panic!("no rule")
        };
        assert_eq!(policy, "comment_only");
        assert_eq!(review_by.unwrap().len(), 10);
        let answer = |message: &str| ServerMsg::Ack {
            ok: true,
            message: message.into(),
        };
        receive(&mut app, answer("author-bob"));
        assert!(app.notice.as_ref().unwrap().contains("author-bob"));
        receive(&mut app, answer("started 'x' on o/r#1"));
        assert_eq!(app.notice, None);
    }

    #[test]
    fn shortcuts_of_the_desktop_are_left_alone() {
        let (mut app, _sent) = connected();
        let _ = app.update(Message::Key(Key::Character("j".into()), Modifiers::CTRL));
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn the_selection_stays_inside_a_shrinking_list() {
        let (mut app, _sent) = connected();
        press(&mut app, "j");
        press(&mut app, "j");
        receive(&mut app, snapshot(vec![pr(1, "review")], true));
        assert_eq!(app.selected, 0);
        receive(&mut app, snapshot(vec![], true));
        assert_eq!(app.selected, 0);
        press(&mut app, "Enter");
    }

    #[test]
    fn narrowing_and_escape() {
        let (mut app, _sent) = connected();
        let _ = app.update(Message::Author(Some("alice".into())));
        assert_eq!(app.rows().len(), 1);
        let _ = app.update(Message::Search("nothing".into()));
        assert_eq!(app.rows().len(), 0);
        // In the field it drops the text, in the list everything.
        let _ = app.update(Message::FieldEscaped);
        assert_eq!(app.rows().len(), 1);
        press(&mut app, "Escape");
        assert_eq!(app.rows().len(), 3);
    }

    #[test]
    fn the_tray_follows_the_board() {
        let (mut app, _sent) = connected();
        assert_eq!(app.tray_status.count, 3);
        assert_eq!(app.tray_status.problem, None);
        let _ = app.update(Message::Tab(Tab::Mine));
        assert_eq!(app.tray_status.count, 3, "filters do not count");
        let _ = app.update(Message::Link(link::Event::Down));
        assert_eq!(app.tray_status.problem.as_deref(), Some("切断"));
        assert_eq!(app.state(), State::Disconnected);
    }

    #[test]
    fn another_protocol_version_is_not_used() {
        let (mut app, _sent) = connected();
        receive(
            &mut app,
            ServerMsg::Hello {
                version: 99,
                pid: 1,
            },
        );
        receive(&mut app, snapshot(vec![], false));
        assert_eq!(app.state(), State::Incompatible);
        assert_eq!(app.board.prs.len(), 4, "its snapshot is ignored");
        // The daemon hanging up does not hide the reason.
        let _ = app.update(Message::Link(link::Event::Down));
        assert_eq!(app.state(), State::Incompatible);
        assert!(!app.send(ClientMsg::Refresh));
        assert!(app.notice.is_some());
    }

    #[test]
    fn stopping_asks_first_while_something_runs() {
        let (mut app, _sent) = connected();
        app.facts.service = Service::Running;
        let mut busy = pr(1, "review");
        busy.running = vec!["まとめを作る".into()];
        receive(&mut app, snapshot(vec![busy], true));
        let _ = app.update(Message::Ask(Command::Restart));
        assert_eq!(app.confirm, Some(Command::Restart));
        assert_eq!(app.facts.busy, None);
        press(&mut app, "Escape");
        assert_eq!(app.confirm, None);
        let _ = app.update(Message::Confirmed(Command::Restart));
        assert_eq!(app.state(), State::Restarting);
        let _ = app.update(Message::CommandDone(Command::Restart, Err("だめ".into())));
        assert_eq!(app.notice.as_deref(), Some("だめ"));
        assert_eq!(app.facts.link, Link::Connecting);
    }

    #[test]
    fn toggling_closes_only_a_window_in_front() {
        let (mut app, _sent) = connected();
        app.tray_shown = true;
        let _ = app.update(Message::Request(Request::Toggle));
        let first = app.window.unwrap().id;
        let _ = app.update(Message::Request(Request::Show));
        assert_eq!(app.window.unwrap().id, first, "already in front");

        // Behind another window: a new one opens in front.
        let w = app.window.as_mut().unwrap();
        w.focused = false;
        w.unfocused_at = Instant::now().checked_sub(Duration::from_secs(5));
        let _ = app.update(Message::Request(Request::Toggle));
        let second = app.window.unwrap().id;
        assert_ne!(second, first);
        // The old one closing is not the end of the new one.
        let _ = app.update(Message::WindowClosed(first));
        assert_eq!(app.window.unwrap().id, second);
        let _ = app.update(Message::WindowClosed(second));
        assert!(app.window.is_none());
    }

    #[test]
    fn scrolling_only_when_the_row_is_cut() {
        assert_eq!(scroll_offset((100.0, 50.0), (0.0, 300.0)), None);
        assert_eq!(scroll_offset((280.0, 50.0), (0.0, 300.0)), Some(30.0));
        assert_eq!(scroll_offset((100.0, 50.0), (120.0, 300.0)), Some(100.0));
    }
}
