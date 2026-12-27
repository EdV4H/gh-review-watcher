//! Drawing the window: the list, its filters and the footer.

use super::app::{row_id, App, Message, LIST, SEARCH};
use crate::board::{ago, has_summary, repo_name, Choice, Tab, TimeFilter};
use crate::health::{Command, Link, Service, State, Tone};
use ghrw_proto::{AutoAction, Pr, Verdict, PROTOCOL_VERSION, SUBMIT_REVIEW};
use iced::widget::text::Wrapping;
use iced::widget::{
    button, column, container, mouse_area, pick_list, row, rule, scrollable, space, text,
    text_input,
};
use iced::{border, window, Alignment, Background, Border, Color, Element, Fill, Font, Theme};
use std::fmt;

pub(super) type El<'a> = Element<'a, Message>;

pub(super) const SMALL: f32 = 12.0;
pub(super) const NORMAL: f32 = 14.0;

pub(super) fn bold() -> Font {
    Font {
        weight: iced::font::Weight::Bold,
        ..Font::with_name("Noto Sans CJK JP")
    }
}

fn is_dark(theme: &Theme) -> bool {
    theme.extended_palette().is_dark
}

/// A colour that reads on the theme's background: the first on light, the
/// second on dark.
fn pick(theme: &Theme, light: u32, dark: u32) -> Color {
    let c = if is_dark(theme) { dark } else { light };
    Color::from_rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub(super) fn red(t: &Theme) -> Color {
    pick(t, 0xb42318, 0xff8a80)
}
pub(super) fn orange(t: &Theme) -> Color {
    pick(t, 0xa84a00, 0xffb060)
}
fn purple(t: &Theme) -> Color {
    pick(t, 0x7a3fc0, 0xcfa5ff)
}
pub(super) fn green(t: &Theme) -> Color {
    pick(t, 0x1a7f37, 0x6fd58a)
}
pub(super) fn blue(t: &Theme) -> Color {
    pick(t, 0x0b63c4, 0x7db8ff)
}
pub(super) fn grey(t: &Theme) -> Color {
    pick(t, 0x5c6670, 0xa3adb8)
}

pub(super) type Paint = fn(&Theme) -> Color;

pub(super) fn note<'a>(s: impl text::IntoFragment<'a>, paint: Paint) -> text::Text<'a> {
    text(s).size(SMALL).style(move |t: &Theme| text::Style {
        color: Some(paint(t)),
    })
}

/// A quiet button: outlined, filled when `on`.
pub(super) fn small_button<'a>(
    label: impl text::IntoFragment<'a>,
    on: bool,
) -> button::Button<'a, Message> {
    button(text(label).size(SMALL))
        .padding([4, 10])
        .style(move |t: &Theme, status| {
            let p = t.extended_palette();
            let pair = match status {
                _ if on => p.primary.base,
                button::Status::Hovered | button::Status::Pressed => p.background.strong,
                _ => p.background.weak,
            };
            let mut text_color = pair.text;
            if status == button::Status::Disabled {
                text_color.a = 0.45;
            }
            button::Style {
                background: Some(pair.color.into()),
                text_color,
                border: border::rounded(6),
                ..button::Style::default()
            }
        })
}

pub fn view(app: &App, _window: window::Id) -> El<'_> {
    let page = match app.detail_pr() {
        Some((detail, pr)) => match app.editing() {
            Some(editing) => super::inline::view(pr, editing),
            None => super::summary::view(app, detail, pr),
        },
        None => column![tabs(app), filters(app), narrow_bar(app), list(app)]
            .spacing(8)
            .height(Fill)
            .into(),
    };
    let content = column![page]
        .push(rule::horizontal(1))
        .push(footer(app))
        .spacing(8)
        .padding(10);
    container(content).width(Fill).height(Fill).into()
}

fn tabs(app: &App) -> El<'_> {
    row(Tab::ALL.map(|tab| {
        let count = app.board.count(tab, &app.shown, app.now);
        let on = app.shown.tab == tab;
        let label = text(format!("{} {count}", tab.label()))
            .size(NORMAL)
            .center()
            .width(Fill);
        button(label)
            .width(Fill)
            .padding([6, 4])
            .style(move |t: &Theme, status| {
                let p = t.extended_palette();
                let pair = match status {
                    _ if on => p.primary.base,
                    button::Status::Hovered => p.background.strong,
                    _ => p.background.weak,
                };
                button::Style {
                    background: Some(pair.color.into()),
                    text_color: pair.text,
                    border: border::rounded(6),
                    ..button::Style::default()
                }
            })
            .on_press(Message::Tab(tab))
            .into()
    }))
    .spacing(4)
    .into()
}

fn filters(app: &App) -> El<'_> {
    let times = TimeFilter::ALL.map(|f| {
        small_button(f.label(), app.shown.filter == f)
            .on_press(Message::Filter(f))
            .into()
    });
    let on = app.shown.summary_only;
    row![
        row(times).spacing(4),
        small_button("まとめあり", on).on_press(Message::SummaryOnly(!on)),
        space::horizontal(),
    ]
    .push(app.refreshing.then(|| note("取得中…", grey)))
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}

/// An entry of the author and repository menus.
#[derive(Debug, Clone, PartialEq)]
enum Pick {
    All,
    One(Choice),
}

impl fmt::Display for Pick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Pick::All => f.write_str("すべて"),
            Pick::One(c) => write!(f, "{}（{}）", repo_name(&c.name), c.count),
        }
    }
}

fn choice_menu<'a>(
    title: &'a str,
    current: Option<&String>,
    choices: Vec<Choice>,
    pick: fn(Option<String>) -> Message,
) -> El<'a> {
    let selected = current.map(|name| {
        let known = choices.iter().find(|c| c.name.eq_ignore_ascii_case(name));
        Pick::One(known.cloned().unwrap_or(Choice {
            name: name.clone(),
            count: 0,
        }))
    });
    let mut options = vec![Pick::All];
    options.extend(choices.into_iter().map(Pick::One));
    pick_list(options, selected, move |p| match p {
        Pick::All => pick(None),
        Pick::One(c) => pick(Some(c.name)),
    })
    .placeholder(title)
    .text_size(SMALL)
    .padding([5, 8])
    .into()
}

fn narrow_bar(app: &App) -> El<'_> {
    let n = &app.shown.narrow;
    row![
        text_input("番号・作者・タイトルで検索（/）", &n.text)
            .id(SEARCH)
            .on_input(Message::Search)
            .on_submit(Message::SearchDone)
            .size(NORMAL)
            .padding([5, 8]),
        choice_menu(
            "作者",
            n.author.as_ref(),
            app.board.authors(&app.shown, app.now),
            Message::Author
        ),
        choice_menu(
            "リポジトリ",
            n.repo.as_ref(),
            app.board.repos(&app.shown, app.now),
            Message::Repo
        ),
    ]
    .push((!n.is_empty()).then(|| small_button("解除", false).on_press(Message::ClearNarrow)))
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

fn placeholder<'a>(title: String, detail: Option<String>, buttons: Vec<El<'a>>) -> El<'a> {
    let mut c = column![text(title).size(16).center()]
        .spacing(10)
        .align_x(Alignment::Center);
    if let Some(detail) = detail {
        c = c.push(note(detail, grey).center());
    }
    if !buttons.is_empty() {
        c = c.push(row(buttons).spacing(8));
    }
    container(c).center(Fill).padding(20).into()
}

fn list(app: &App) -> El<'_> {
    match app.facts.link {
        Link::Connecting => placeholder("接続中…".into(), None, vec![]),
        Link::Down => down(app),
        Link::Incompatible => {
            let version = app.other_version.unwrap_or_default();
            let (detail, buttons) = if app.facts.can_restart() {
                (
                    "前の版の daemon が残っています。再起動すると新しい版になります。",
                    vec![control(Command::Restart)],
                )
            } else {
                ("daemon と画面アプリを同じ版にそろえてください。", vec![])
            };
            placeholder(
                format!(
                    "daemon の版が違います（daemon: {version}、画面アプリ: {PROTOCOL_VERSION}）"
                ),
                Some(detail.into()),
                buttons,
            )
        }
        Link::Connected if app.shown.tab == Tab::Auto => auto_list(app),
        Link::Connected => pr_list(app),
    }
}

fn down(app: &App) -> El<'_> {
    let detail = match app.facts.service {
        Service::Unavailable => {
            "`gh-review-watcher daemon` を起動してください。3 秒ごとにつなぎ直します。"
        }
        Service::NotInstalled => {
            "PR の取得は daemon がします。「起動」で動かすと、ログイン時にも起動します。"
        }
        Service::Stopped => "PR の取得は daemon がします。「起動」で動きます。",
        Service::Running => "3 秒ごとにつなぎ直しています。",
    };
    let title = match app.state() {
        State::Disconnected => "daemon が動いていません".to_string(),
        state => format!("daemon: {}", state.label()),
    };
    let mut buttons = vec![];
    if app.facts.can_start() {
        buttons.push(control(Command::Start));
    } else if app.facts.can_restart() {
        buttons.push(control(Command::Restart));
    }
    buttons.push(
        small_button("再接続", false)
            .on_press(Message::Reconnect)
            .into(),
    );
    placeholder(title, Some(detail.into()), buttons)
}

fn control<'a>(command: Command) -> El<'a> {
    let label = match command {
        Command::Start => "起動",
        Command::Restart => "再起動",
        Command::Stop => "停止",
    };
    small_button(label, true)
        .on_press(Message::Ask(command))
        .into()
}

fn row_style(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, status| {
        let p = t.extended_palette();
        let mut background = p.primary.base.color;
        background.a = match status {
            _ if selected => 0.22,
            button::Status::Hovered | button::Status::Pressed => 0.09,
            _ => 0.0,
        };
        button::Style {
            background: Some(background.into()),
            text_color: p.background.base.text,
            border: border::rounded(6),
            ..button::Style::default()
        }
    }
}

/// A clickable row, with an id to scroll to it.
fn list_row<'a>(app: &App, i: usize, content: impl Into<El<'a>>) -> El<'a> {
    let selected = i == app.selected;
    let row = button(content)
        .width(Fill)
        .padding([6, 8])
        .style(row_style(selected))
        .on_press(Message::Click(i));
    let row = container(row);
    let row = row.id(row_id(i));
    if app.shown.tab == Tab::Auto {
        return row.into();
    }
    mouse_area(row).on_right_press(Message::Details(i)).into()
}

fn scrolling<'a>(rows: Vec<El<'a>>) -> El<'a> {
    // The bar has its own place, so it does not cover the rows' right end.
    scrollable(column(rows).spacing(2))
        .id(LIST)
        .spacing(4)
        .width(Fill)
        .height(Fill)
        .into()
}

fn pr_list(app: &App) -> El<'_> {
    let rows = app.rows();
    if rows.is_empty() {
        let (title, detail) = if !app.shown.narrow.is_empty() {
            (
                "絞り込みに合う PR はありません",
                Some("「解除」（Esc）で全部出ます。"),
            )
        } else if app.shown.summary_only {
            (
                "まとめのある PR はありません",
                Some("「まとめあり」（s）を外すと全部出ます。"),
            )
        } else if app.board.polled_at.is_empty() {
            ("最初の取得を待っています…", None)
        } else if app.shown.tab == Tab::Today {
            ("今やることはありません", None)
        } else {
            ("PR はありません", None)
        };
        return placeholder(title.into(), detail.map(String::from), vec![]);
    }
    let rows = rows.into_iter().enumerate();
    scrolling(
        rows.map(|(i, pr)| list_row(app, i, pr_row(app, pr)))
            .collect(),
    )
}

fn pr_row<'a>(app: &App, pr: &'a Pr) -> El<'a> {
    // Number and author come first and are always whole; the rest gives way.
    let one_line = |s: String, paint: Paint| note(s, paint).wrapping(Wrapping::None);
    let mut meta = row![
        one_line(format!("#{}", pr.number), plain).font(bold()),
        one_line(pr.author.clone(), plain),
        one_line(repo_name(&pr.repo).to_string(), grey),
    ]
    .spacing(8);
    if let Some(v) = &pr.verdict {
        meta = meta.push(one_line(verdict_text(v), grey));
    }
    meta = meta.push(one_line(ago(&pr.updated_at, app.now), grey));
    if let Some(rule) = &pr.rule {
        let policy = pr.policy_label.as_ref().or(pr.policy.as_ref());
        let kind = if rule.guard { "ガード" } else { "ルール" };
        let late = if rule.expired {
            "（見直し日を過ぎています）"
        } else {
            ""
        };
        meta = meta.push(one_line(
            format!(
                "{kind} {} → {}{late}",
                rule.id,
                policy.map_or("", String::as_str)
            ),
            if rule.expired { orange } else { grey },
        ));
    }
    let title = text(pr.title.replace('\n', " "))
        .size(NORMAL)
        .wrapping(Wrapping::WordOrGlyph);
    let mut line = row![
        badge(pr),
        column![title, container(meta).width(Fill).clip(true)]
            .spacing(3)
            .width(Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if !pr.running.is_empty() {
        let names: Vec<&str> = pr
            .running
            .iter()
            .map(|n| {
                if n == SUBMIT_REVIEW {
                    "レビューの送信"
                } else {
                    n
                }
            })
            .collect();
        line = line.push(note(format!("実行中: {}", names.join("、")), blue));
    }
    if pr.auto_merge.is_some() {
        line = line.push(chip("自動マージ", green));
    }
    if pr.verdict.as_ref().is_some_and(has_summary) {
        let paint = if pr.recommended_action.is_some() {
            orange
        } else {
            grey
        };
        line = line.push(chip("まとめ", paint));
    }
    line.into()
}

pub(super) fn plain(t: &Theme) -> Color {
    t.extended_palette().background.base.text
}

fn verdict_text(v: &Verdict) -> String {
    match v.state.as_str() {
        "reviewing" => "Claude レビュー中".to_string(),
        "skipped" => "見送り".to_string(),
        _ => format!("must {} / want {} / nit {}", v.must, v.want, v.nit),
    }
}

fn chip(label: &str, paint: Paint) -> El<'_> {
    container(note(label, paint).wrapping(Wrapping::None))
        .padding([1, 6])
        .style(move |t: &Theme| container::Style {
            border: Border {
                color: paint(t).scale_alpha(0.6),
                width: 1.0,
                radius: 4.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

pub(super) fn badge(pr: &Pr) -> El<'_> {
    let paint: Paint = match pr.status.as_deref() {
        Some("ci_failed" | "conflict") => red,
        Some("new" | "rereview" | "decide" | "action") => orange,
        Some("reviewing" | "auto") => purple,
        Some("approved" | "ready") => green,
        _ => grey,
    };
    let label = match &pr.status_label {
        Some(label) => label.as_str(),
        None if pr.kind == "assigned" => "アサイン",
        None => "—",
    };
    container(note(label, paint).font(bold()).wrapping(Wrapping::None))
        .center_x(96)
        .padding([3, 4])
        .clip(true)
        .style(move |t: &Theme| container::Style {
            background: Some(Background::Color(paint(t).scale_alpha(0.16))),
            border: border::rounded(10),
            ..container::Style::default()
        })
        .into()
}

fn auto_list(app: &App) -> El<'_> {
    let rows = app.board.auto_rows(&app.shown.narrow);
    if rows.is_empty() {
        let title = if app.shown.narrow.is_empty() {
            "自動で進めたものはまだありません"
        } else {
            "絞り込みに合うものはありません"
        };
        return placeholder(title.into(), None, vec![]);
    }
    let rows = rows.into_iter().enumerate();
    scrolling(
        rows.map(|(i, a)| list_row(app, i, auto_row(app, a)))
            .collect(),
    )
}

fn auto_row<'a>(app: &App, a: &'a AutoAction) -> El<'a> {
    let mut detail = format!("方針 {}（{}）", a.policy, a.rule);
    if !a.note.is_empty() {
        detail = format!("{detail} · {}", a.note);
    }
    column![
        row![
            text(&a.action).size(NORMAL).font(bold()),
            text(format!("{}#{}", a.repo, a.number)).size(NORMAL),
            space::horizontal(),
            note(ago(&a.at, app.now), grey),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        note(detail, grey),
    ]
    .spacing(3)
    .into()
}

/// What the state in the footer offers when it is clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DaemonItem {
    Reconnect,
    Control(Command),
    OpenLog,
}

impl fmt::Display for DaemonItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DaemonItem::Reconnect => "再接続",
            DaemonItem::Control(Command::Start) => "起動",
            DaemonItem::Control(Command::Restart) => "再起動",
            DaemonItem::Control(Command::Stop) => "停止（次のログインまで）",
            DaemonItem::OpenLog => "ログを開く",
        })
    }
}

/// For a menu that keeps its title: the title is a label, not a hint to
/// choose something.
pub(super) fn menu_style(t: &Theme, status: pick_list::Status) -> pick_list::Style {
    let base = pick_list::default(t, status);
    pick_list::Style {
        placeholder_color: base.text_color,
        ..base
    }
}

fn daemon_menu(app: &App) -> El<'_> {
    let state = app.state();
    let paint: Paint = match state.tone() {
        Tone::Good => green,
        Tone::Busy => blue,
        Tone::Warning => orange,
        Tone::Bad => red,
        Tone::Off => grey,
    };
    let mut items = vec![DaemonItem::Reconnect];
    if app.facts.can_start() {
        items.push(DaemonItem::Control(Command::Start));
    }
    if app.facts.can_restart() {
        items.push(DaemonItem::Control(Command::Restart));
    }
    if app.facts.can_stop() {
        items.push(DaemonItem::Control(Command::Stop));
    }
    items.push(DaemonItem::OpenLog);
    let dot = container(space().width(8).height(8)).style(move |t: &Theme| container::Style {
        background: Some(paint(t).into()),
        border: border::rounded(4),
        ..container::Style::default()
    });
    let menu = pick_list(items, None::<DaemonItem>, |item| match item {
        DaemonItem::Reconnect => Message::Reconnect,
        DaemonItem::Control(command) => Message::Ask(command),
        DaemonItem::OpenLog => Message::OpenLog,
    })
    .placeholder(state.label())
    .text_size(SMALL)
    .padding([4, 8])
    .style(menu_style);
    row![dot, menu].spacing(6).align_y(Alignment::Center).into()
}

fn footer(app: &App) -> El<'_> {
    let mut c = column![].spacing(4);
    if let Some(e) = &app.poll_error {
        c = c.push(note(format!("取得に失敗: {e}"), red));
    }
    for w in &app.board.warnings {
        c = c.push(note(w, orange));
    }
    if let Some(n) = &app.notice {
        c = c.push(note(n, grey));
    }
    if app.facts.is_foreign() {
        c = c.push(note(
            "端末などで起動した daemon につながっています。止めるときは、起動した場所でしてください。",
            grey,
        ));
    }
    if let Some(command) = app.confirm {
        let label = if command == Command::Restart {
            "再起動する"
        } else {
            "停止する"
        };
        c = c.push(
            row![
                note("まとめの作成など、実行中のものも止まります。", orange),
                space::horizontal(),
                small_button(label, true).on_press(Message::Confirmed(command)),
                small_button("やめる", false).on_press(Message::Cancel),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    let updated = ago(&app.board.polled_at, app.now);
    let connected = app.facts.link == Link::Connected;
    c.push(
        row![daemon_menu(app)]
            .push((connected && !updated.is_empty()).then(|| note(format!("更新 {updated}"), grey)))
            .push(space::horizontal())
            .push(
                small_button("取り直す（r）", false)
                    .on_press_maybe(connected.then_some(Message::Refresh)),
            )
            .push(small_button("終了", false).on_press(Message::Quit))
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .into()
}
