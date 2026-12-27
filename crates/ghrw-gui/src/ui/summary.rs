//! Drawing one PR: Claude's summary and findings, or the PR's description
//! while there is no summary, and what can be done with it.

use super::app::{App, Detail, Message};
use super::view::{
    badge, blue, bold, green, grey, menu_style, note, orange, plain, red, small_button, El, Paint,
    NORMAL, SMALL,
};
use crate::detail::{
    self, location, permalink, rule_targets, running_text, summary_is_stale, target_label,
    Commands, Tone, RULE_POLICIES, RULE_REVIEW_DAYS,
};
use crate::draft::can_inline;
use ghrw_core::rules::Policy;
use ghrw_proto::{About, Finding, Pr, RuleTarget, Verdict};
use iced::widget::{
    button, column, container, markdown, pick_list, row, rule, scrollable, space, text,
};
use iced::{border, Alignment, Fill, Font, Theme};
use std::fmt;

pub fn view<'a>(app: &'a App, detail: &'a Detail, pr: &'a Pr) -> El<'a> {
    let top = row![
        link("‹ 一覧に戻る（Esc）", Message::Back),
        space::horizontal(),
    ]
    .push(app.refreshing.then(|| note("取得中…", grey)))
    .push(link("ブラウザで開く", Message::OpenUrl(pr.url.clone())))
    .spacing(12)
    .align_y(Alignment::Center);
    let title = row![
        badge(pr),
        column![
            text(pr.title.replace('\n', " ")).size(16).font(bold()),
            note(meta(pr), grey),
        ]
        .spacing(3)
        .width(Fill),
    ]
    .spacing(10);
    let body = scrollable(container(review(app, detail, pr)).padding(2))
        .spacing(4)
        .width(Fill)
        .height(Fill);
    column![top, title, body]
        .push(stale(pr))
        .push(rules(detail, pr))
        .push(commands(pr, can_inline(pr, app.board.has_submit_review)))
        .spacing(8)
        .height(Fill)
        .into()
}

pub(super) fn stale<'a>(pr: &Pr) -> Option<El<'a>> {
    let s = "まとめの後に push されました。まとめを作り直してください。";
    summary_is_stale(pr).then(|| note(s, orange).into())
}

/// Text that acts like a link.
pub(super) fn link<'a>(label: impl text::IntoFragment<'a>, message: Message) -> El<'a> {
    button(text(label).size(SMALL))
        .padding([2, 0])
        .style(|t: &Theme, status| button::Style {
            text_color: match status {
                button::Status::Hovered | button::Status::Pressed => plain(t),
                _ => blue(t),
            },
            ..button::Style::default()
        })
        .on_press(message)
        .into()
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn meta(pr: &Pr) -> String {
    let mut parts = vec![
        format!("#{}", pr.number),
        pr.author.clone(),
        pr.repo.clone(),
    ];
    if let Some(v) = pr.verdict.as_ref().filter(|v| !v.reviewed_sha.is_empty()) {
        parts.push(format!("レビュー対象 {}", short(&v.reviewed_sha)));
        if summary_is_stale(pr) {
            parts.push(format!("head {}", short(&pr.head_sha)));
        }
    }
    parts.join(" · ")
}

/// A box in the colour of `paint`, with a line at its left when `marked`.
fn boxed<'a>(content: impl Into<El<'a>>, paint: Paint, marked: bool) -> El<'a> {
    let inner = container(content)
        .padding(8)
        .width(Fill)
        .style(move |t: &Theme| container::Style {
            background: Some(paint(t).scale_alpha(0.1).into()),
            border: border::rounded(6),
            ..container::Style::default()
        });
    if !marked {
        return inner.into();
    }
    // The line is what shows of a coloured box behind the first one.
    container(
        container(inner)
            .style(|t: &Theme| container::Style {
                background: Some(t.palette().background.into()),
                border: border::rounded(6),
                ..container::Style::default()
            })
            .width(Fill),
    )
    .padding(iced::padding::left(3))
    .style(move |t: &Theme| container::Style {
        background: Some(paint(t).into()),
        border: border::rounded(6),
        ..container::Style::default()
    })
    .into()
}

fn review<'a>(app: &'a App, detail: &'a Detail, pr: &'a Pr) -> El<'a> {
    let Some(v) = &pr.verdict else {
        let how = match &pr.summary_action {
            Some(name) => format!("下の「{name}」で作れます。"),
            None if pr.kind == "review" => {
                "config.toml の [[actions]] に「まとめを作る」を足すと、ここから作れます。".into()
            }
            None => "まとめは、レビューを頼まれた PR で作れます。".into(),
        };
        return no_summary(app, detail, pr, "まとめはまだありません", how);
    };
    match v.state.as_str() {
        "reviewing" => no_summary(
            app,
            detail,
            pr,
            "Claude がまとめを作っています…",
            "終わると自動で表示されます。".into(),
        ),
        "skipped" => column![
            boxed(
                text("このコミットは見送りにしました。次に push されると、また一覧に出ます。")
                    .size(NORMAL),
                grey,
                false
            ),
            findings(pr, v),
        ]
        .spacing(8)
        .into(),
        _ => column![alert(v), findings(pr, v)].spacing(8).into(),
    }
}

/// The overview, coloured like the comment it would post.
fn alert(v: &Verdict) -> El<'_> {
    let paint: Paint = match detail::tone(v) {
        Tone::Caution => red,
        Tone::Warning => orange,
        Tone::Note => blue,
    };
    let counts = format!("must {} / want {} / nit {}", v.must, v.want, v.nit);
    let summary = v.summary.as_deref().filter(|s| !s.is_empty());
    boxed(
        column![note(counts, paint).font(bold())]
            .push(summary.map(|s| text(s).size(NORMAL)))
            .spacing(4),
        paint,
        true,
    )
}

fn findings<'a>(pr: &'a Pr, v: &'a Verdict) -> El<'a> {
    if v.findings.is_empty() {
        let missing = v.must + v.want + v.nit > 0;
        return column![]
            .push(missing.then(|| {
                note(
                    "指摘の中身は判定ファイルにありません（古い形式です）。まとめを作り直すと表示されます。",
                    grey,
                )
            }))
            .into();
    }
    let cards = v.findings.iter().enumerate();
    column(cards.map(|(i, f)| finding(i + 1, f, permalink(f, &pr.repo, &v.reviewed_sha))))
        .spacing(8)
        .into()
}

fn finding(index: usize, f: &Finding, url: Option<String>) -> El<'_> {
    let head = row![
        note(format!("{index}."), grey),
        severity(&f.severity),
        text(&f.title).size(NORMAL).font(bold()).width(Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let mut card = column![head].spacing(4);
    if !f.path.is_empty() {
        card = card.push(match url {
            Some(url) => link(location(f), Message::OpenUrl(url)),
            None => note(location(f), grey).into(),
        });
    }
    for (label, part) in [
        ("問題", &f.problem),
        ("影響", &f.impact),
        ("提案", &f.suggestion),
    ] {
        if !part.is_empty() {
            card = card.push(
                row![
                    note(label, plain).font(bold()),
                    note(part, plain).width(Fill)
                ]
                .spacing(8),
            );
        }
    }
    boxed(card, grey, false)
}

pub(super) fn severity(severity: &str) -> El<'_> {
    let paint: Paint = match severity {
        "must" => red,
        "want" => orange,
        _ => grey,
    };
    container(note(severity, paint).font(bold()))
        .padding([0, 6])
        .style(move |t: &Theme| container::Style {
            background: Some(paint(t).scale_alpha(0.18).into()),
            border: border::rounded(8),
            ..container::Style::default()
        })
        .into()
}

/// Without a summary, show the PR as its author describes it.
fn no_summary<'a>(
    app: &'a App,
    detail: &'a Detail,
    pr: &'a Pr,
    title: &'a str,
    how: String,
) -> El<'a> {
    let head = boxed(
        column![text(title).size(NORMAL).font(bold()), note(how, grey)].spacing(2),
        grey,
        false,
    );
    column![head]
        .push(
            pr.about
                .as_ref()
                .map(|about| described(app, detail, pr, about)),
        )
        .spacing(10)
        .into()
}

fn described<'a>(app: &App, detail: &'a Detail, pr: &'a Pr, about: &'a About) -> El<'a> {
    let size = row![
        note(format!("+{}", about.additions), green),
        note(format!("−{}", about.deletions), red),
        note(format!("{} ファイル", about.changed_files), grey),
        note(format!("{} → {}", about.head, about.base), grey),
    ]
    .spacing(8);
    let mut c = column![size].spacing(8);
    if !pr.labels.is_empty() {
        c = c.push(note(format!("ラベル: {}", pr.labels.join(", ")), grey));
    }
    if !about.files.is_empty() {
        let label = if detail.show_files {
            "▾ 変更ファイル"
        } else {
            "▸ 変更ファイル"
        };
        c = c.push(link(label, Message::Files));
        if detail.show_files {
            let more = (about.changed_files as usize).saturating_sub(about.files.len());
            let files = column(about.files.iter().map(|f| note(f, plain).into()));
            c = c.push(
                files
                    .push((more > 0).then(|| note(format!("ほか {more} 件"), grey)))
                    .spacing(2)
                    .padding(iced::padding::left(12)),
            );
        }
    }
    c = c.push(rule::horizontal(1));
    if detail.items.is_empty() {
        return c.push(note("説明は書かれていません。", grey)).into();
    }
    c.push(description(app, &detail.items)).into()
}

fn description<'a>(app: &App, items: &'a [markdown::Item]) -> El<'a> {
    let theme = app.theme();
    let mut settings = markdown::Settings::with_text_size(NORMAL, &theme);
    settings.h1_size = 19.into();
    settings.h2_size = 17.into();
    settings.h3_size = 15.into();
    settings.h4_size = NORMAL.into();
    settings.code_size = SMALL.into();
    settings.style.font = Font::with_name("Noto Sans CJK JP");
    settings.style.link_color = blue(&theme);
    settings.style.inline_code_color = plain(&theme);
    settings.style.inline_code_highlight.background = grey(&theme).scale_alpha(0.2).into();
    markdown::view_with(items, settings, &Viewer)
}

struct Viewer;

impl<'a> markdown::Viewer<'a, Message> for Viewer {
    /// Written by other people: `open_url` refuses all but web links.
    fn on_link_click(url: markdown::Uri) -> Message {
        Message::OpenUrl(url)
    }

    /// The usual one is black in a light window and not in a fixed width.
    fn code_block(
        &self,
        settings: markdown::Settings,
        _language: Option<&'a str>,
        code: &'a str,
        _lines: &'a [markdown::Text],
    ) -> El<'a> {
        let code = text(code.trim_end())
            .size(settings.code_size)
            .font(Font::MONOSPACE)
            .wrapping(text::Wrapping::None);
        let scroll =
            scrollable(container(code).padding(8)).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ));
        container(scroll)
            .width(Fill)
            .style(|t: &Theme| container::Style {
                background: Some(grey(t).scale_alpha(0.14).into()),
                border: border::rounded(6),
                ..container::Style::default()
            })
            .into()
    }
}

/// A rule target or policy in a menu.
#[derive(Debug, Clone, PartialEq)]
struct Named<T>(T, String);

impl<T> fmt::Display for Named<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.1)
    }
}

fn rules<'a>(detail: &'a Detail, pr: &'a Pr) -> Option<El<'a>> {
    let named = |t: RuleTarget| {
        let label = target_label(&t);
        Named(t, label)
    };
    let targets: Vec<_> = rule_targets(pr).into_iter().map(named).collect();
    if targets.is_empty() {
        return None;
    }
    let chosen = detail.rule_target.clone().map(named);
    let ready = chosen.is_some() && detail.rule_policy.is_some();
    let mut line = row![
        note("ルール", grey),
        pick_list(targets, chosen, |n| Message::RuleTarget(n.0))
            .placeholder("対象を選んで追加")
            .text_size(SMALL)
            .padding([4, 8]),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if detail.rule_target.is_some() {
        let policies: Vec<Named<Policy>> = RULE_POLICIES
            .iter()
            .map(|(p, label)| Named(*p, label.to_string()))
            .collect();
        let policy = policies
            .iter()
            .find(|n| Some(n.0) == detail.rule_policy)
            .cloned();
        line = line
            .push(
                pick_list(policies, policy, |n| Message::RulePolicy(n.0))
                    .placeholder("方針")
                    .text_size(SMALL)
                    .padding([4, 8]),
            )
            .push(small_button("追加", ready).on_press_maybe(ready.then_some(Message::AddRule)))
            .push(note(format!("見直しは {RULE_REVIEW_DAYS} 日後"), grey));
    }
    Some(line.into())
}

const INLINE: &str = "指摘を選んでインラインコメントで送る…";

/// Everything that can be done with the PR: the button does the likely
/// thing, the menu has the rest.
fn commands(pr: &Pr, inline: bool) -> El<'_> {
    if let Some(running) = running_text(pr) {
        return boxed(text(running).size(NORMAL).width(Fill).center(), blue, false);
    }
    let own = Commands::of(pr);
    let Some(mut c) = own.or_else(|| inline.then(Commands::default)) else {
        return note(
            "この PR に出せる操作はありません（[[actions]] の when を確認してください）。",
            grey,
        )
        .into();
    };
    if inline {
        c.others.push(INLINE.to_string());
    }
    let menu = (!c.others.is_empty()).then(|| {
        let title = if c.primary.is_some() {
            "ほかの操作"
        } else {
            "操作を選ぶ"
        };
        pick_list(c.others, None::<String>, |name| {
            if name == INLINE {
                Message::Inline
            } else {
                Message::Run(name)
            }
        })
        .placeholder(title)
        .text_size(NORMAL)
        .padding([7, 10])
        .style(menu_style)
    });
    let primary = c.primary.map(|name| {
        let label = if c.recommended {
            format!("{name}（おすすめ）")
        } else {
            name.clone()
        };
        button(text(label).size(NORMAL).width(Fill).center())
            .width(Fill)
            .padding([7, 10])
            .style(|t: &Theme, status| button::Style {
                border: border::rounded(6),
                ..button::primary(t, status)
            })
            .on_press(Message::Run(name))
    });
    row![].push(primary).push(menu).spacing(6).into()
}
