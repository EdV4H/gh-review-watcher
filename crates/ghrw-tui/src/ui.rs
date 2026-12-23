use crate::app::{target_label, App, RuleDialog, RuleStage, Tab, RULE_POLICIES};
use ghrw_core::github::{PrKind, PullRequest};
use ghrw_core::status::Status;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState,
    },
    Frame,
};

pub fn draw(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(f.area());
    let (tabs_area, table_area, status_area, help_area) =
        (chunks[0], chunks[1], chunks[2], chunks[3]);

    // Tabs
    let mut tab_spans = vec![Span::raw(" ")];
    for (i, tab) in Tab::ALL.iter().enumerate() {
        let text = format!(" {} {} ({}) ", i + 1, tab.label(), app.count_in(*tab));
        let style = if *tab == app.tab {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        tab_spans.push(Span::styled(text, style));
        tab_spans.push(Span::raw(" "));
    }
    f.render_widget(Paragraph::new(Line::from(tab_spans)), tabs_area);

    // PR Table
    let header = Row::new(vec![
        Cell::from("Kind"),
        Cell::from("Status"),
        Cell::from("Rule"),
        Cell::from("Verdict"),
        Cell::from("Repo"),
        Cell::from("#"),
        Cell::from("Title"),
        Cell::from("Labels"),
        Cell::from("Author"),
        Cell::from("Updated"),
    ])
    .style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    );

    let filtered = app.filtered_prs();

    let rows: Vec<Row> = filtered
        .iter()
        .map(|pr| {
            let kind_cell = Cell::from(pr.kind.label()).style(match pr.kind {
                PrKind::Review => Style::default().fg(Color::Magenta),
                PrKind::Mine => Style::default().fg(Color::Green),
                PrKind::Assignee => Style::default().fg(Color::Blue),
            });
            let status_cell = match pr.status {
                Some(st) => Cell::from(st.label()).style(status_style(st)),
                None => Cell::from("-").style(Style::default().fg(Color::DarkGray)),
            };
            let rule_cell = rule_cell(pr);
            let verdict_cell = match &pr.verdict {
                Some(v) if v.must > 0 => {
                    Cell::from(v.summary()).style(Style::default().fg(Color::Red))
                }
                Some(v) => Cell::from(v.summary()),
                None => Cell::from(""),
            };
            Row::new(vec![
                kind_cell,
                status_cell,
                rule_cell,
                verdict_cell,
                Cell::from(pr.repo().to_string()),
                Cell::from(format!("#{}", pr.number)),
                title_cell(pr),
                Cell::from(Span::styled(
                    pr.labels_str(),
                    Style::default().fg(Color::Cyan),
                )),
                Cell::from(pr.author().to_string()),
                Cell::from(pr.updated_short().to_string()),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(9),
        Constraint::Length(13),
        Constraint::Length(26),
        Constraint::Length(9),
        Constraint::Percentage(15),
        Constraint::Length(7),
        Constraint::Percentage(30),
        Constraint::Percentage(15),
        Constraint::Percentage(10),
        Constraint::Percentage(12),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" {} ", app.tab.label())),
        )
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol(">> ");

    let mut state = TableState::default();
    if !filtered.is_empty() {
        state.select(Some(app.selected));
    }
    if app.tab == Tab::Auto {
        draw_auto_actions(f, app, table_area);
    } else {
        f.render_stateful_widget(table, table_area, &mut state);
    }

    // Status bar
    let status = if let (None, Some(notice)) = (&app.error, &app.notice) {
        Line::from(vec![Span::styled(
            format!(" {notice}"),
            Style::default().fg(Color::Green),
        )])
    } else if app.error.is_none() && !app.warnings.is_empty() {
        Line::from(vec![
            Span::styled(
                " ! ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {}", app.warnings.join(" / ")),
                Style::default().fg(Color::Yellow),
            ),
            Span::raw(format!(
                " | {}/{} PRs | {}",
                filtered.len(),
                app.prs.len(),
                app.last_updated
            )),
        ])
    } else if let Some(ref err) = app.error {
        Line::from(vec![
            Span::styled("ERROR: ", Style::default().fg(Color::Red)),
            Span::raw(err.as_str()),
        ])
    } else if app.refreshing {
        Line::from(vec![
            Span::styled(
                " Refreshing...",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                " | {}/{} PRs | Filter: {} | Last updated: {}",
                filtered.len(),
                app.prs.len(),
                app.filter_label(),
                app.last_updated
            )),
        ])
    } else {
        Line::from(vec![
            Span::styled(
                format!(" {}/{} PRs", filtered.len(), app.prs.len()),
                Style::default().fg(Color::Green),
            ),
            Span::raw(format!(
                " | Filter: {} | Last updated: {}",
                app.filter_label(),
                app.last_updated
            )),
        ])
    };
    f.render_widget(Paragraph::new(status), status_area);

    // Keybinds help
    let help = Line::from(vec![
        Span::styled(" q", Style::default().fg(Color::Cyan)),
        Span::raw(":quit "),
        Span::styled("j/k", Style::default().fg(Color::Cyan)),
        Span::raw(":move "),
        Span::styled("Enter", Style::default().fg(Color::Cyan)),
        Span::raw(":open "),
        Span::styled("r", Style::default().fg(Color::Cyan)),
        Span::raw(":refresh "),
        Span::styled("1-4", Style::default().fg(Color::Cyan)),
        Span::raw(":tab "),
        Span::styled("Tab", Style::default().fg(Color::Cyan)),
        Span::raw(":filter "),
        Span::styled("s", Style::default().fg(Color::Cyan)),
        Span::raw(":まとめあり "),
        Span::styled("a", Style::default().fg(Color::Cyan)),
        Span::raw(":actions "),
        Span::styled("R", Style::default().fg(Color::Cyan)),
        Span::raw(":rule"),
        Span::styled(
            format!("   [{}]", app.mode),
            Style::default().fg(Color::DarkGray),
        ),
    ]);
    f.render_widget(Paragraph::new(help), help_area);

    if let Some(dialog) = &app.rule_dialog {
        draw_rule_dialog(f, dialog);
    }

    // Manual-action popup menu (opened with `a`).
    if app.show_action_menu && !app.action_names.is_empty() {
        let items: Vec<ListItem> = app
            .action_names
            .iter()
            .map(|n| ListItem::new(n.clone()))
            .collect();
        // Size the popup to the content, centered.
        let width = app
            .action_names
            .iter()
            .map(|n| n.len())
            .max()
            .unwrap_or(10)
            .clamp(12, 50) as u16
            + 6;
        let height = (app.action_names.len() as u16).min(15) + 2;
        let area = centered_rect(width, height, f.area());
        let list = List::new(items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Actions (Enter:run  Esc:close) "),
            )
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");
        let mut state = ListState::default();
        state.select(Some(app.action_selected));
        f.render_widget(Clear, area); // clear the area behind the popup
        f.render_stateful_widget(list, area, &mut state);
    }
}

/// Policy and deciding rule, e.g. `自動 payments`. Yellow with `!` once the
/// rule is past its `review_by`; grey for the default policy.
fn rule_cell(pr: &PullRequest) -> Cell<'static> {
    let Some(policy) = pr.policy else {
        return Cell::from("");
    };
    match &pr.rule {
        Some(r) => {
            let text = format!(
                "{} {}{}",
                policy.label(),
                r.id,
                if r.expired { " !" } else { "" }
            );
            let style = if r.expired {
                Style::default().fg(Color::Yellow)
            } else if policy.is_auto() {
                Style::default().fg(Color::Cyan)
            } else {
                Style::default()
            };
            Cell::from(text).style(style)
        }
        None => Cell::from(policy.label()).style(Style::default().fg(Color::DarkGray)),
    }
}

fn status_style(st: Status) -> Style {
    let style = Style::default();
    match st {
        Status::New | Status::Rereview | Status::Decide | Status::Action => {
            style.fg(Color::Yellow).add_modifier(Modifier::BOLD)
        }
        Status::CiFailed | Status::Conflict => style.fg(Color::Red).add_modifier(Modifier::BOLD),
        Status::Ready | Status::Approved => style.fg(Color::Green),
        Status::Reviewing | Status::Auto => style.fg(Color::Cyan),
        Status::WaitingAuthor | Status::WaitingReview => style.fg(Color::Gray),
        Status::Draft | Status::Skipped => style.fg(Color::DarkGray),
    }
}

/// A rectangle of the given width/height centered within `area`.
fn draw_auto_actions(f: &mut Frame, app: &App, area: Rect) {
    let header = Row::new([
        "When", "Action", "Repo", "#", "Rule", "Policy", "SHA", "Note",
    ])
    .style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    );
    let rows: Vec<Row> = app
        .auto_actions
        .iter()
        .map(|a| {
            let when = chrono::DateTime::parse_from_rfc3339(&a.at)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_else(|_| a.at.clone());
            let action_style = match a.action.as_str() {
                "approve" => Style::default().fg(Color::Green),
                "comment" => Style::default().fg(Color::Cyan),
                _ => Style::default().fg(Color::Gray),
            };
            Row::new(vec![
                Cell::from(when),
                Cell::from(a.action.clone()).style(action_style),
                Cell::from(a.repo.clone()),
                Cell::from(format!("#{}", a.number)),
                Cell::from(a.rule.clone()),
                Cell::from(a.policy.clone()),
                Cell::from(a.sha.chars().take(7).collect::<String>()),
                Cell::from(a.note.clone()),
            ])
        })
        .collect();
    let widths = [
        Constraint::Length(12),
        Constraint::Length(9),
        Constraint::Percentage(18),
        Constraint::Length(7),
        Constraint::Length(18),
        Constraint::Length(21),
        Constraint::Length(8),
        Constraint::Min(10),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" 自動で進めたもの "),
        )
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol(">> ");
    let mut state = TableState::default();
    if !app.auto_actions.is_empty() {
        state.select(Some(app.selected));
    }
    f.render_stateful_widget(table, area, &mut state);
}

fn draw_rule_dialog(f: &mut Frame, dialog: &RuleDialog) {
    let (title, items, selected): (String, Vec<String>, usize) = match dialog.stage {
        RuleStage::Target => (
            format!(" {} に当てるルール: 対象 ", dialog.pr_label),
            dialog.targets.iter().map(target_label).collect(),
            dialog.target,
        ),
        RuleStage::Policy => (
            format!(" {} の方針 ", target_label(&dialog.targets[dialog.target])),
            RULE_POLICIES
                .iter()
                .map(|p| format!("{} ({})", p.label(), p.id()))
                .collect(),
            dialog.policy,
        ),
    };
    let width = items
        .iter()
        .map(|i| i.chars().count() * 2)
        .chain([title.chars().count() * 2])
        .max()
        .unwrap_or(20)
        .clamp(30, 90) as u16
        + 4;
    let height = items.len() as u16 + 3;
    let area = centered_rect(width, height, f.area());
    let list = List::new(items.into_iter().map(ListItem::new).collect::<Vec<_>>())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(title)
                .title_bottom(" Enter:次へ / 追加  Esc:やめる "),
        )
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("> ");
    let mut state = ListState::default();
    state.select(Some(selected));
    f.render_widget(Clear, area);
    f.render_stateful_widget(list, area, &mut state);
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

/// The title, after an "auto-merge" mark when GitHub's auto-merge is on.
fn title_cell(pr: &PullRequest) -> Cell<'static> {
    let title = Span::raw(pr.title.clone());
    match pr.detail.auto_merge {
        Some(_) => Cell::from(Line::from(vec![
            Span::styled("auto-merge ", Style::default().fg(Color::Green)),
            title,
        ])),
        None => Cell::from(title),
    }
}
