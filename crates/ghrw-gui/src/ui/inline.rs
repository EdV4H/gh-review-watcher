//! Picking findings, editing their texts and sending them as one review.

use super::app::Message;
use super::summary::{link, severity, stale};
use super::view::{blue, bold, grey, note, small_button, El, NORMAL, SMALL};
use crate::detail::{location, permalink, running_text, summary_is_stale};
use crate::draft::{self, Draft, EVENTS};
use ghrw_proto::{Finding, Pr, ReviewDraft, Verdict};
use iced::widget::{
    button, checkbox, column, container, mouse_area, row, scrollable, space, stack, text,
    text_editor,
};
use iced::{border, Alignment, Fill, Theme};

pub const PAGE: &str = "inline";

/// Which text is edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Body,
    Comment(usize),
}

/// A draft with its texts, as they are edited.
pub struct Editing {
    pub draft: Draft,
    /// What it was made from.
    findings: Vec<Finding>,
    texts: Vec<text_editor::Content>,
    body: text_editor::Content,
}

impl Editing {
    pub fn of(v: &Verdict) -> Self {
        let content = |f: &Finding| text_editor::Content::with_text(&draft::inline_body(f));
        Editing {
            draft: Draft::of(v),
            findings: v.findings.clone(),
            texts: v.findings.iter().map(content).collect(),
            body: text_editor::Content::with_text(v.summary.as_deref().unwrap_or_default()),
        }
    }

    pub fn is_of(&self, v: &Verdict) -> bool {
        self.draft.sha == v.reviewed_sha && self.findings == v.findings
    }

    pub fn edit(&mut self, part: Part, action: text_editor::Action) {
        let content = match part {
            Part::Body => Some(&mut self.body),
            Part::Comment(i) => self.texts.get_mut(i),
        };
        if let Some(content) = content {
            content.perform(action);
        }
    }

    pub fn review(&self) -> ReviewDraft {
        let texts: Vec<String> = self.texts.iter().map(|t| t.text()).collect();
        self.draft.review(&self.findings, &texts, self.body.text())
    }
}

/// Whether this can go out now.
pub fn can_send(pr: &Pr, review: &ReviewDraft) -> bool {
    pr.running.is_empty() && !summary_is_stale(pr) && draft::can_send(review)
}

pub fn view<'a>(pr: &'a Pr, editing: &'a Editing) -> El<'a> {
    let draft = &editing.draft;
    let review = editing.review();
    let top = row![
        link("‹ まとめに戻る（Esc）", Message::Back),
        space::horizontal(),
        note(
            format!(
                "{}#{} · {}/{} 件を選択",
                pr.repo,
                pr.number,
                review.comments.len(),
                editing.findings.len()
            ),
            grey
        ),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let rows = editing.findings.iter().zip(&editing.texts).enumerate();
    let page = column(rows.map(|(i, (f, content))| {
        let picked = draft.is_picked(i) && draft::has_place(f);
        finding(i, f, content, picked, permalink(f, &pr.repo, &draft.sha))
    }))
    .push(note("レビューの本文", grey).font(bold()))
    .push(editor(Part::Body, &editing.body))
    .push(note(
        "差分に出ていない行の指摘は、インラインにできないので本文の「差分外の指摘」に入ります。",
        grey,
    ))
    .spacing(8)
    .padding(2);
    let page = scrollable(page)
        .id(PAGE)
        .spacing(4)
        .width(Fill)
        .height(Fill);

    let events = row(EVENTS.iter().map(|(event, label)| {
        small_button(*label, *event == draft.event)
            .on_press(Message::Event(event))
            .into()
    }))
    .spacing(4);
    let label = running_text(pr).unwrap_or_else(|| format!("送る（{} 件）", review.comments.len()));
    let send = button(text(label).size(NORMAL).center())
        .padding([7, 24])
        .style(|t: &Theme, status| button::Style {
            border: border::rounded(6),
            ..button::primary(t, status)
        })
        .on_press_maybe(can_send(pr, &review).then_some(Message::SendInline));
    column![top, page]
        .push(stale(pr))
        .push(
            row![events, space::horizontal(), send]
                .spacing(8)
                .align_y(Alignment::Center),
        )
        .spacing(8)
        .height(Fill)
        .into()
}

fn finding<'a>(
    i: usize,
    f: &'a Finding,
    content: &'a text_editor::Content,
    picked: bool,
    url: Option<String>,
) -> El<'a> {
    let toggle = draft::has_place(f).then_some(move |on| Message::Pick(i, on));
    let head = row![
        checkbox(picked).size(16).on_toggle_maybe(toggle),
        severity(&f.severity),
        text(&f.title).size(NORMAL).font(bold()).width(Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let place = match url {
        Some(url) => link(location(f), Message::OpenUrl(url)),
        None if f.path.is_empty() => note("行が分からないので送れません", grey).into(),
        None => note(location(f), grey).into(),
    };
    container(
        column![head, place]
            .push(picked.then(|| editor(Part::Comment(i), content)))
            .spacing(4),
    )
    .padding(8)
    .width(Fill)
    .style(move |t: &Theme| {
        let paint = if picked { blue(t) } else { grey(t) };
        container::Style {
            background: Some(paint.scale_alpha(0.08).into()),
            border: border::rounded(6),
            ..container::Style::default()
        }
    })
    .into()
}

/// As high as its text, so the page scrolls and not the editor. The editor
/// would keep the wheel to itself; what lies over it hands that to the page.
fn editor(part: Part, content: &text_editor::Content) -> El<'_> {
    let editor = text_editor(content)
        .on_action(move |action| Message::Edit(part, action))
        .size(SMALL + 1.0)
        .padding(8)
        .min_height(48)
        .wrapping(text::Wrapping::WordOrGlyph);
    let wheel = mouse_area(space().width(Fill).height(Fill)).on_scroll(Message::Wheel);
    stack![editor, wheel].into()
}
