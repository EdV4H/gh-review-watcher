use crate::log::log;
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize, Clone)]
pub struct Config {
    #[serde(default = "default_interval")]
    pub interval: u64,

    #[serde(default)]
    pub on_new_pr: Vec<ActionCommand>,

    /// Runs every poll cycle against ALL current PRs (not just new ones).
    /// Each hook runs at most once per PR (tracked by repo+number+hook name).
    #[serde(default)]
    pub on_poll: Vec<ActionCommand>,

    /// Runs when a previously tracked PR disappears from the list
    /// (e.g., merged, closed, or review request removed).
    #[serde(default)]
    pub on_remove: Vec<ActionCommand>,

    #[serde(default)]
    pub on_select: Option<SelectCommand>,

    /// Manual actions the user can pick from a popup menu (key `a`) and run
    /// against the selected PR. Each has a display `name` and a `command`
    /// (same `{repo}/{number}/{title}/{author}/{url}/{labels}` templating).
    #[serde(default)]
    pub actions: Vec<ActionCommand>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ActionCommand {
    pub name: String,
    pub command: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct SelectCommand {
    pub command: String,
}

fn default_interval() -> u64 {
    120
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval: default_interval(),
            on_new_pr: Vec::new(),
            on_poll: Vec::new(),
            on_remove: Vec::new(),
            on_select: None,
            actions: Vec::new(),
        }
    }
}

pub fn config_path() -> PathBuf {
    // Check XDG-style ~/.config first (common on Linux and user preference on macOS),
    // then fall back to platform-native config dir (~/Library/Application Support on macOS)
    if let Ok(home) = std::env::var("HOME") {
        let xdg_path = PathBuf::from(&home)
            .join(".config")
            .join("gh-review-watcher")
            .join("config.toml");
        if xdg_path.exists() {
            return xdg_path;
        }
    }

    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("gh-review-watcher")
        .join("config.toml")
}


pub fn load_config() -> Config {
    let path = config_path();
    if path.exists() {
        let content = fs::read_to_string(&path).unwrap_or_default();
        match toml::from_str::<Config>(&content) {
            Ok(config) => {
                log(&format!(
                    "Config loaded: interval={}, on_new_pr={} hooks, on_poll={} hooks, on_remove={} hooks, on_select={}, actions={}",
                    config.interval,
                    config.on_new_pr.len(),
                    config.on_poll.len(),
                    config.on_remove.len(),
                    config.on_select.is_some(),
                    config.actions.len()
                ));
                config
            }
            Err(e) => {
                log(&format!("Config parse error: {e}"));
                eprintln!("Warning: failed to parse config: {e}");
                Config::default()
            }
        }
    } else {
        log(&format!("Config not found at {}", path.display()));
        Config::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_examples_parse() {
        for (name, text) in [
            (
                "examples/config.toml",
                include_str!("../../../examples/config.toml"),
            ),
            (
                "config.example.toml",
                include_str!("../../../config.example.toml"),
            ),
        ] {
            let cfg: Config = toml::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(cfg.interval > 0, "{name}");
        }
    }

    #[test]
    fn empty_config_uses_defaults() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.interval, 120);
        assert!(cfg.on_new_pr.is_empty() && cfg.actions.is_empty() && cfg.on_select.is_none());
    }
}
