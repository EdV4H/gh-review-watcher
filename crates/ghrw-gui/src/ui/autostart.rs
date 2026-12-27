//! Starting the tray icon at login, with an XDG autostart entry.

use super::tray::APP_ID;
use std::path::{Path, PathBuf};

const NAME: &str = "gh-review-watcher-gui";

/// `~/.config/autostart/<app id>.desktop`
fn path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|config| config.join("autostart").join(format!("{APP_ID}.desktop")))
}

pub fn is_on() -> bool {
    path().is_some_and(|p| p.exists())
}

pub fn set(on: bool) -> Result<(), String> {
    let path = path().ok_or("HOME がありません")?;
    set_at(&path, on, &program()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Where PATH finds this program, which stays the same after an update (Nix
/// puts every version at another place); else the file that runs.
fn program() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join(NAME))
        .find(|p| p.is_absolute() && p.is_file())
        .or_else(running)
        .unwrap_or_else(|| NAME.into())
}

/// After an update the file that runs is gone, and Linux says so in its name.
fn running() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let name = exe.to_str().and_then(|s| s.strip_suffix(" (deleted)"));
    Some(name.map(PathBuf::from).unwrap_or(exe))
}

fn set_at(path: &Path, on: bool, program: &Path) -> std::io::Result<()> {
    if !on {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, entry(program))
}

/// Quoted as the Desktop Entry Specification asks for `Exec`.
fn entry(program: &Path) -> String {
    let mut exec = String::new();
    for c in program.display().to_string().chars() {
        match c {
            // A backslash is escaped for the string, then for the quotes.
            '\\' => exec.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                exec.push_str(r"\\");
                exec.push(c);
            }
            '%' => exec.push_str("%%"),
            c => exec.push(c),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=gh-review-watcher\nIcon={APP_ID}\nExec=\"{exec}\" --tray\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_on_and_off() {
        let dir = std::env::temp_dir().join(format!("ghrw-gui-autostart-{}", std::process::id()));
        let path = dir.join("autostart/x.desktop");
        let program = Path::new("/home/deck/.local/bin/gh-review-watcher-gui");
        set_at(&path, false, program).unwrap();
        set_at(&path, true, program).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\nExec=\"/home/deck/.local/bin/gh-review-watcher-gui\" --tray\n"));
        set_at(&path, false, program).unwrap();
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn odd_paths_are_quoted() {
        let text = entry(Path::new(r#"/a b/100%/$x"#));
        assert!(text.contains(r#"Exec="/a b/100%%/\\$x" --tray"#), "{text}");
    }
}
