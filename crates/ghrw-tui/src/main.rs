mod app;
mod ui;

use app::{App, Tab};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use ghrw_core::store::{self, AutoAction, Store};
use ghrw_core::watcher::{self, WatcherEvent};
use ghrw_core::{action, config, rules};
use ratatui::prelude::CrosstermBackend;
use ratatui::Terminal;
use std::io::stdout;
use tokio::sync::mpsc;

const RECORD_USAGE: &str = "usage: gh-review-watcher record-action <owner/repo> <number> <action> \
[--policy P] [--rule R] [--sha SHA] [--note TEXT]

Record something automation did (shown in the TUI's 自動で進めたもの tab).
<action> is free text such as comment, approve or skip.";

/// `gh-review-watcher record-action ...`, called by automation hooks.
fn record_action(args: &[String]) -> Result<(), String> {
    let mut positional = Vec::new();
    let mut a = AutoAction::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value\n{RECORD_USAGE}"))
        };
        match arg.as_str() {
            "--policy" => a.policy = value("--policy")?,
            "--rule" => a.rule = value("--rule")?,
            "--sha" => a.sha = value("--sha")?,
            "--note" => a.note = value("--note")?,
            "-h" | "--help" => return Err(RECORD_USAGE.to_string()),
            other => positional.push(other.to_string()),
        }
    }
    let [repo, number, action] = positional.as_slice() else {
        return Err(RECORD_USAGE.to_string());
    };
    a.repo = repo.clone();
    a.number = number
        .trim_start_matches('#')
        .parse()
        .map_err(|_| format!("not a PR number: {number}"))?;
    a.action = action.clone();
    Store::open(&store::default_path())?.record_action(&a)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("record-action") {
        if let Err(e) = record_action(&args[2..]) {
            eprintln!("{e}");
            std::process::exit(2);
        }
        return Ok(());
    }

    let cfg = config::load_config();

    // Setup terminal
    enable_raw_mode()?;
    stdout().execute(EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new();
    // Populate the manual-action menu labels from config.
    app.action_names = cfg.actions.iter().map(|a| a.name.clone()).collect();

    // Start watcher
    let (tx, mut rx) = mpsc::unbounded_channel();
    let refresh = watcher::spawn_watcher(cfg.clone(), tx.clone());

    loop {
        // Draw
        terminal.draw(|f| ui::draw(f, &app))?;

        // Handle events with a short timeout so we can also check watcher messages
        if crossterm::event::poll(std::time::Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    app.notice = None;
                    // The rule popup (R) takes keys while open.
                    if let Some(dialog) = app.rule_dialog.as_mut() {
                        match key.code {
                            KeyCode::Char('j') | KeyCode::Down => dialog.down(),
                            KeyCode::Char('k') | KeyCode::Up => dialog.up(),
                            KeyCode::Esc | KeyCode::Char('q') => app.rule_dialog = None,
                            KeyCode::Enter => {
                                if let Some((target, policy)) = dialog.confirm() {
                                    app.rule_dialog = None;
                                    let review_by = chrono::Local::now().date_naive()
                                        + chrono::Duration::days(app::RULE_REVIEW_DAYS);
                                    app.notice = Some(
                                        match rules::append_rule(
                                            &rules::rules_path(),
                                            &target,
                                            policy,
                                            Some(review_by),
                                        ) {
                                            Ok(id) => {
                                                let _ = refresh.send(());
                                                format!(
                                                    "ルール {id}（{}）を rules.toml に追加しました。見直し日 {review_by}",
                                                    policy.label()
                                                )
                                            }
                                            Err(e) => format!("ルールを追加できませんでした: {e}"),
                                        },
                                    );
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }
                    // When the manual-action popup is open, keys drive the menu.
                    if app.show_action_menu {
                        match key.code {
                            KeyCode::Char('j') | KeyCode::Down => app.action_menu_next(),
                            KeyCode::Char('k') | KeyCode::Up => app.action_menu_prev(),
                            KeyCode::Esc | KeyCode::Char('a') | KeyCode::Char('q') => {
                                app.close_action_menu();
                            }
                            KeyCode::Enter => {
                                let idx = app.action_selected;
                                if let (Some(pr), Some(act)) =
                                    (app.selected_pr(), cfg.actions.get(idx))
                                {
                                    action::run_command(&act.command, pr);
                                }
                                app.close_action_menu();
                            }
                            _ => {}
                        }
                        continue;
                    }
                    match key.code {
                        KeyCode::Char('q') => {
                            app.should_quit = true;
                        }
                        KeyCode::Char('j') | KeyCode::Down => app.next(),
                        KeyCode::Char('k') | KeyCode::Up => app.previous(),
                        KeyCode::Char('a') => app.open_action_menu(),
                        KeyCode::Enter => {
                            if let Some(pr) = app.selected_pr() {
                                if let Some(ref on_select) = cfg.on_select {
                                    action::run_command(&on_select.command, pr);
                                } else {
                                    // Default: open URL
                                    action::run_command("open {url}", pr);
                                }
                            }
                        }
                        KeyCode::Tab => app.toggle_filter(),
                        KeyCode::Char('1') => app.set_tab(Tab::Today),
                        KeyCode::Char('2') => app.set_tab(Tab::Review),
                        KeyCode::Char('3') => app.set_tab(Tab::Mine),
                        KeyCode::Char('4') => app.set_tab(Tab::Auto),
                        KeyCode::Char('R') => app.open_rule_dialog(),
                        KeyCode::Char('r') => {
                            // Manual refresh: ask the watcher to poll now
                            app.refreshing = true;
                            let _ = refresh.send(());
                        }
                        _ => {}
                    }
                }
            }
        }

        // Process watcher events
        while let Ok(ev) = rx.try_recv() {
            match ev {
                WatcherEvent::Updated(snap) => {
                    app.auto_actions = snap.auto_actions;
                    app.warnings = snap.warnings;
                    app.update_prs(snap.prs);
                }
                WatcherEvent::Error(e) => app.set_error(e),
            }
        }

        if app.should_quit {
            break;
        }
    }

    // Restore terminal
    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;

    Ok(())
}
