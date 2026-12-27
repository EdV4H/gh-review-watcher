#[cfg(target_os = "linux")]
fn main() {
    std::process::exit(ghrw_gui::ui::main());
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("gh-review-watcher-gui is for Linux; on macOS use the menu bar app (gui/macos)");
    std::process::exit(1);
}
