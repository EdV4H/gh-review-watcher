use crate::github::PullRequest;
use crate::log::log;
use crate::rules::Policy;
use crate::status::Status;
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

    /// Runs when a PR's status changes between two polls (any kind of PR,
    /// including the viewer's own). `{prev_status}` holds the old status.
    #[serde(default)]
    pub on_status_change: Vec<ActionCommand>,

    #[serde(default)]
    pub on_select: Option<SelectCommand>,

    /// Sends a review with inline comments that a client put together from a
    /// summary. The command gets `{"sha", "event", "body", "comments": [{"path",
    /// "line_start", "line_end", "body"}]}` on stdin.
    #[serde(default)]
    pub submit_review: Option<SelectCommand>,

    /// Notifications that the daemon shows itself.
    #[serde(default)]
    pub notify: NotifyConfig,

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
    /// Optional filter; the hook only runs for PRs it matches.
    #[serde(default)]
    pub when: Option<When>,
    /// For `[[actions]]`: the clients highlight this button when the PR's
    /// verdict recommends one of these (`approve`, `comment`,
    /// `request_changes`). `summary` marks the action that makes a summary.
    #[serde(default)]
    pub recommend: Vec<String>,
}

impl ActionCommand {
    /// Running this makes the PR's summary: marked so, or the bundled
    /// `auto-review ... report`.
    pub fn makes_summary(&self) -> bool {
        self.recommend.iter().any(|r| r == "summary")
            || (self.command.contains("auto-review ")
                && self.command.split_whitespace().any(|w| w == "report"))
    }

    pub fn matches(&self, pr: &PullRequest, prev_status: Option<Status>) -> bool {
        self.when
            .as_ref()
            .is_none_or(|w| w.matches(pr, prev_status))
    }
}

/// Hook filter. Every list that is set must contain the PR's value; an empty
/// or missing list matches anything.
///
/// ```toml
/// [[on_status_change]]
/// name = "notify-ci"
/// command = "..."
/// when = { kind = ["mine"], status = ["ci_failed", "conflict"] }
/// ```
#[derive(Debug, Deserialize, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct When {
    /// `review`, `mine` or `assigned`.
    #[serde(default, deserialize_with = "one_or_many")]
    pub kind: Vec<String>,
    /// Status ids, see [`Status::id`]. `to` is accepted as an alias.
    #[serde(default, alias = "to", deserialize_with = "one_or_many")]
    pub status: Vec<String>,
    /// Status ids before the change (only meaningful for `on_status_change`).
    /// `from` is accepted as an alias.
    #[serde(default, alias = "from", deserialize_with = "one_or_many")]
    pub prev_status: Vec<String>,
    /// Policy ids from `rules.toml` (`ask`, `comment_only`, ...).
    #[serde(default, deserialize_with = "one_or_many")]
    pub policy: Vec<String>,
    /// Rule or guard ids from `rules.toml`.
    #[serde(default, deserialize_with = "one_or_many")]
    pub rule: Vec<String>,
    /// `true`: only PRs with auto-merge on; `false`: only PRs without it.
    #[serde(default)]
    pub auto_merge: Option<bool>,
}

/// Accept `"x"` as well as `["x", "y"]`.
fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
    })
}

impl When {
    /// Asks for PRs that automation is to handle (`to = "auto"`).
    pub fn wants_auto(&self) -> bool {
        self.status.iter().any(|s| s == Status::Auto.id())
    }

    pub fn matches(&self, pr: &PullRequest, prev_status: Option<Status>) -> bool {
        fn ok(list: &[String], value: Option<&str>) -> bool {
            list.is_empty() || value.is_some_and(|v| list.iter().any(|x| x == v))
        }
        ok(&self.kind, Some(pr.kind.id()))
            && ok(&self.status, pr.status.map(|s| s.id()))
            && ok(&self.prev_status, prev_status.map(|s| s.id()))
            && ok(&self.policy, pr.policy.map(|p| p.id()))
            && ok(&self.rule, pr.rule.as_ref().map(|r| r.id.as_str()))
            && self
                .auto_merge
                .is_none_or(|on| on == pr.detail.auto_merge.is_some())
    }

    /// Values that are not known kinds, status ids or policies, for a config
    /// warning. Rule ids are not checked: rules.toml can change at any time.
    pub fn unknown_values(&self) -> Vec<String> {
        let kinds = ["review", "mine", "assigned"];
        let mut bad: Vec<String> = self
            .kind
            .iter()
            .filter(|k| !kinds.contains(&k.as_str()))
            .cloned()
            .collect();
        bad.extend(
            self.status
                .iter()
                .chain(&self.prev_status)
                .filter(|s| Status::from_id(s).is_none())
                .cloned(),
        );
        bad.extend(
            self.policy
                .iter()
                .filter(|p| Policy::from_id(p).is_none())
                .cloned(),
        );
        bad
    }
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct NotifyConfig {
    /// Linux only: on macOS the menu bar app shows them.
    #[serde(default = "yes")]
    pub desktop: bool,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self { desktop: true }
    }
}

fn yes() -> bool {
    true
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
            on_status_change: Vec::new(),
            on_select: None,
            submit_review: None,
            notify: NotifyConfig::default(),
            actions: Vec::new(),
        }
    }
}

impl Config {
    /// Problems that do not stop the config from loading, such as a `when`
    /// filter naming a status that does not exist (it would never match).
    pub fn warnings(&self) -> Vec<String> {
        let hooks = [
            ("on_new_pr", &self.on_new_pr),
            ("on_poll", &self.on_poll),
            ("on_remove", &self.on_remove),
            ("on_status_change", &self.on_status_change),
        ];
        let mut out = Vec::new();
        for (group, list) in hooks {
            for hook in list {
                let bad = hook
                    .when
                    .as_ref()
                    .map(When::unknown_values)
                    .unwrap_or_default();
                if !bad.is_empty() {
                    out.push(format!(
                        "{group} '{}': unknown value(s) in `when`: {}",
                        hook.name,
                        bad.join(", ")
                    ));
                }
            }
        }
        out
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

impl Config {
    /// `examples/config.starter.toml`: buttons only, nothing automatic. The
    /// app's own daemon uses it when there is no config.toml, so the summary
    /// buttons are there without any setup.
    pub fn starter() -> Self {
        toml::from_str(STARTER).expect("examples/config.starter.toml parses (tested)")
    }
}

const STARTER: &str = include_str!("../../../examples/config.starter.toml");

/// Whether the user has a config.toml.
pub fn has_config() -> bool {
    config_path().exists()
}

pub fn load_config() -> Config {
    let path = config_path();
    if path.exists() {
        let content = fs::read_to_string(&path).unwrap_or_default();
        match toml::from_str::<Config>(&content) {
            Ok(config) => {
                for warning in config.warnings() {
                    log(&format!("Config warning: {warning}"));
                    eprintln!("Warning: {warning}");
                }
                log(&format!(
                    "Config loaded: interval={}, on_new_pr={} hooks, on_poll={} hooks, on_remove={} hooks, on_status_change={} hooks, on_select={}, actions={}",
                    config.interval,
                    config.on_new_pr.len(),
                    config.on_poll.len(),
                    config.on_remove.len(),
                    config.on_status_change.len(),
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
            assert!(cfg.warnings().is_empty(), "{name}: {:?}", cfg.warnings());
        }
    }

    #[test]
    fn starter_config_only_has_things_to_press() {
        let cfg = Config::starter();
        assert!(cfg.warnings().is_empty(), "{:?}", cfg.warnings());
        assert!(cfg.on_new_pr.is_empty());
        assert!(cfg.on_poll.is_empty());
        assert!(cfg.on_remove.is_empty());
        assert!(cfg.on_status_change.is_empty());
        assert!(cfg.submit_review.is_some());
        // Every button's script ships in the app, or is a common tool.
        for a in &cfg.actions {
            let known = [
                "auto-review",
                "submit-review",
                "auto-merge",
                "gh pr",
                "gh api",
                "gh-review-watcher copy",
            ];
            assert!(known.iter().any(|k| a.command.contains(k)), "{}", a.command);
        }
        let makes: Vec<_> = cfg.actions.iter().filter(|a| a.makes_summary()).collect();
        assert_eq!(makes.len(), 1);
        assert_eq!(makes[0].name, "まとめを作る");
    }

    #[test]
    fn empty_config_uses_defaults() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.interval, 120);
        assert!(cfg.on_new_pr.is_empty() && cfg.actions.is_empty() && cfg.on_select.is_none());
        assert!(cfg.notify.desktop);
        let off: Config = toml::from_str("[notify]\ndesktop = false").unwrap();
        assert!(!off.notify.desktop);
    }

    #[test]
    fn when_filters_by_kind_status_and_prev_status() {
        let cfg: Config = toml::from_str(
            r#"
            [[on_status_change]]
            name = "ci"
            command = "echo"
            when = { kind = ["mine"], status = ["ci_failed"], prev_status = ["waiting_review"] }
            "#,
        )
        .unwrap();
        let hook = &cfg.on_status_change[0];
        let mut pr = PullRequest {
            kind: crate::github::PrKind::Mine,
            status: Some(Status::CiFailed),
            ..PullRequest::default()
        };
        assert!(hook.matches(&pr, Some(Status::WaitingReview)));
        assert!(!hook.matches(&pr, Some(Status::Ready)));
        assert!(!hook.matches(&pr, None));
        pr.kind = crate::github::PrKind::Review;
        assert!(!hook.matches(&pr, Some(Status::WaitingReview)));
        assert!(cfg.warnings().is_empty());
    }

    #[test]
    fn when_filters_by_auto_merge() {
        let cfg: Config = toml::from_str(
            r#"
            [[actions]]
            name = "on"
            command = "echo"
            when = { kind = "mine", auto_merge = false }

            [[actions]]
            name = "off"
            command = "echo"
            when = { auto_merge = true }
            "#,
        )
        .unwrap();
        let mut pr = PullRequest {
            kind: crate::github::PrKind::Mine,
            ..PullRequest::default()
        };
        assert!(cfg.actions[0].matches(&pr, None));
        assert!(!cfg.actions[1].matches(&pr, None));
        pr.detail.auto_merge = Some("SQUASH".into());
        assert!(!cfg.actions[0].matches(&pr, None));
        assert!(cfg.actions[1].matches(&pr, None));
        assert!(cfg.warnings().is_empty());
    }

    #[test]
    fn hook_without_when_matches_everything() {
        let cfg: Config = toml::from_str("[[on_new_pr]]\nname = \"a\"\ncommand = \"b\"").unwrap();
        assert!(cfg.on_new_pr[0].matches(&PullRequest::default(), None));
    }

    #[test]
    fn unknown_when_values_are_warned() {
        let cfg: Config = toml::from_str(
            r#"
            [[on_status_change]]
            name = "typo"
            command = "echo"
            when = { kind = ["mien"], status = ["ci_fail"] }
            "#,
        )
        .unwrap();
        let w = cfg.warnings();
        assert_eq!(w.len(), 1);
        assert!(
            w[0].contains("mien") && w[0].contains("ci_fail"),
            "{}",
            w[0]
        );
    }

    #[test]
    fn unknown_when_keys_are_rejected() {
        let err = toml::from_str::<Config>(
            "[[on_poll]]\nname = \"a\"\ncommand = \"b\"\nwhen = { state = [\"new\"] }",
        )
        .unwrap_err();
        assert!(err.to_string().contains("state"), "{err}");
    }

    #[test]
    fn when_accepts_design_doc_spelling() {
        let cfg: Config = toml::from_str(
            r#"
            [[on_status_change]]
            name = "auto-rereview"
            when = { kind = "review", to = ["rereview"], from = "waiting_author", policy = ["comment_then_approve"] }
            command = "x"
            "#,
        )
        .unwrap();
        let w = cfg.on_status_change[0].when.clone().unwrap();
        assert_eq!(w.kind, vec!["review"]);
        assert_eq!(w.status, vec!["rereview"]);
        assert_eq!(w.prev_status, vec!["waiting_author"]);
        assert!(cfg.warnings().is_empty());
        let mut pr = PullRequest {
            kind: crate::github::PrKind::Review,
            status: Some(Status::Rereview),
            policy: Some(Policy::CommentThenApprove),
            ..PullRequest::default()
        };
        assert!(cfg.on_status_change[0].matches(&pr, Some(Status::WaitingAuthor)));
        pr.policy = Some(Policy::Ask);
        assert!(!cfg.on_status_change[0].matches(&pr, Some(Status::WaitingAuthor)));
    }

    #[test]
    fn when_rule_filter_and_policy_warning() {
        let cfg: Config = toml::from_str(
            "[[on_new_pr]]\nname = \"a\"\ncommand = \"b\"\nwhen = { rule = \"payments\", policy = \"autopilot\" }",
        )
        .unwrap();
        assert_eq!(cfg.warnings().len(), 1);
        let pr = PullRequest {
            rule: Some(crate::rules::RuleMatch {
                id: "payments".into(),
                ..Default::default()
            }),
            ..PullRequest::default()
        };
        let w = cfg.on_new_pr[0].when.as_ref().unwrap();
        assert!(w.rule == vec!["payments"] && w.policy == vec!["autopilot"]);
        assert!(
            !cfg.on_new_pr[0].matches(&pr, None),
            "policy autopilot never matches"
        );
    }
}
