mod app;
mod backend;
mod ui;

use app::{App, Tab};
use backend::{Backend, UiEvent};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use ghrw_core::store::{self, AutoAction, Store};
use ghrw_core::{action, config, platform};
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

const USAGE: &str = "usage:
  gh-review-watcher [--standalone]   TUI. Uses the daemon if it is running;
                                     --standalone polls in this process instead
  gh-review-watcher daemon           poll and run hooks; serve TUI/GUI clients
  gh-review-watcher daemon --print-launchd-plist
                                     print a launchd agent that runs the daemon at login
  gh-review-watcher open <url>       open a web page in the browser (macOS and Linux)
  gh-review-watcher copy <text>      put text on the clipboard (macOS and Linux)
  gh-review-watcher record-action ...  record an automatic action (see --help)";

/// `open <url>` / `copy <text>`, for the config's commands.
fn desktop_command(name: &str, args: &[String]) -> Result<(), String> {
    match (name, args) {
        ("open", [url]) => platform::open_url(url),
        ("copy", [text]) => platform::copy_text(text),
        _ => Err(format!("{name} takes one argument\n\n{USAGE}")),
    }
}

/// The browser's launcher can take a while; the TUI must not wait for it.
fn open_in_background(url: String) {
    std::thread::spawn(move || {
        if let Err(e) = platform::open_url(&url) {
            ghrw_core::log::log(&e);
        }
    });
}

async fn run_daemon(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    match args.first().map(String::as_str) {
        None => {
            ghrw_daemon::env::prepare_path();
            // The app carries the scripts the starter buttons call; a plain
            // binary may not, so there an absent config stays empty.
            let cfg = if ghrw_daemon::env::in_app_bundle() && !config::has_config() {
                ghrw_core::log::log("No config.toml: using the starter config");
                config::Config::starter()
            } else {
                config::load_config()
            };
            ghrw_daemon::run(cfg).await?;
            Ok(())
        }
        Some("--print-launchd-plist") => {
            let exe = std::env::current_exe()?;
            let path = std::env::var("PATH").unwrap_or_default();
            let log_dir = ghrw_core::store::default_path()
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default();
            print!("{}", ghrw_daemon::launchd_plist(&exe, &path, &log_dir));
            Ok(())
        }
        Some(other) => {
            eprintln!("unknown daemon argument: {other}\n\n{USAGE}");
            std::process::exit(2);
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if matches!(args.get(1).map(String::as_str), Some("-h" | "--help")) {
        println!("{USAGE}");
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("record-action") {
        if let Err(e) = record_action(&args[2..]) {
            eprintln!("{e}");
            std::process::exit(2);
        }
        return Ok(());
    }

    if let Some(name @ ("open" | "copy")) = args.get(1).map(String::as_str) {
        if let Err(e) = desktop_command(name, &args[2..]) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    if args.get(1).map(String::as_str) == Some("daemon") {
        return run_daemon(&args[2..]).await;
    }
    let standalone = args.iter().skip(1).any(|a| a == "--standalone");
    if let Some(unknown) = args.iter().skip(1).find(|a| *a != "--standalone") {
        eprintln!("unknown argument: {unknown}\n\n{USAGE}");
        std::process::exit(2);
    }

    // Commands the TUI runs itself may call this binary.
    ghrw_daemon::env::append_own_dir();
    let cfg = config::load_config();

    // Use the daemon when one is running; otherwise poll in this process.
    let (tx, mut rx) = mpsc::unbounded_channel();
    let socket = ghrw_daemon::socket_path();
    let source = if !standalone && std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        Backend::remote(socket, tx)
    } else {
        Backend::local(cfg.clone(), tx)
    };

    // Setup terminal
    enable_raw_mode()?;
    stdout().execute(EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;

    let mut app = App::new();
    app.mode = source.label();
    // Populate the manual-action menu labels from config (the daemon's list
    // replaces it in daemon mode).
    app.action_names = cfg.actions.iter().map(|a| a.name.clone()).collect();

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
                                    app.notice = Some(source.add_rule(&target, policy, review_by));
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
                                if let (Some(pr), Some(name)) =
                                    (app.selected_pr(), app.action_names.get(idx))
                                {
                                    source.run_action(name, pr);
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
                                    open_in_background(pr.url.clone());
                                }
                            }
                        }
                        KeyCode::Tab => app.toggle_filter(),
                        KeyCode::Char('s') => app.toggle_summary_only(),
                        KeyCode::Char('1') => app.set_tab(Tab::Today),
                        KeyCode::Char('2') => app.set_tab(Tab::Review),
                        KeyCode::Char('3') => app.set_tab(Tab::Mine),
                        KeyCode::Char('4') => app.set_tab(Tab::Auto),
                        KeyCode::Char('R') => app.open_rule_dialog(),
                        KeyCode::Char('r') => {
                            // Manual refresh: ask the watcher (or daemon) to poll now
                            app.refreshing = true;
                            source.refresh();
                        }
                        _ => {}
                    }
                }
            }
        }

        // Process watcher events
        while let Ok(ev) = rx.try_recv() {
            match ev {
                UiEvent::Snapshot { snap, actions } => {
                    if let Some(actions) = actions {
                        app.action_names = actions;
                    }
                    app.auto_actions = snap.auto_actions;
                    app.warnings = snap.warnings;
                    app.update_prs(snap.prs);
                }
                UiEvent::Error(e) => app.set_error(e),
                UiEvent::Notice(n) => app.notice = Some(n),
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
