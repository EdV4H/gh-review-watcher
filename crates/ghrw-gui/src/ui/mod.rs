//! The window (iced) and the tray icon (ksni).

mod app;
mod autostart;
mod control;
mod inline;
mod link;
mod service;
mod summary;
mod tray;
mod view;

use control::Request;

const USAGE: &str = "usage: gh-review-watcher-gui [--toggle | --tray]

Shows the PRs the daemon watches. One runs per user: starting it again shows
the window of the one that runs.

  --toggle   show the window, or close it when it is in front (for a shortcut)
  --tray     start with only the tray icon (for starting at login)";

/// Returns the exit code.
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let request = match words.as_slice() {
        [] => Request::Show,
        ["--toggle"] => Request::Toggle,
        ["--tray"] => Request::Nothing,
        ["-h" | "--help"] => {
            println!("{USAGE}");
            return 0;
        }
        ["-V" | "--version"] => {
            println!("gh-review-watcher-gui {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    let socket = ghrw_daemon::socket_path();
    match control::claim(&socket.with_file_name("gui.sock"), request) {
        Ok(true) => {}
        Ok(false) => return 0,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    }
    match app::run(socket, request != Request::Nothing) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("画面を開けませんでした: {e}");
            1
        }
    }
}
