use chrono::{DateTime, Local, Utc};
use ghrw_core::github::{PrKind, PullRequest};
use ghrw_core::rules::{Policy, RuleTarget};
use ghrw_core::store::AutoAction;
use std::cmp::Reverse;

/// Which slice of the list is shown. Switched with 1-3.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    /// Review requests and own PRs where the next move is the viewer's.
    Today,
    /// Someone else's PRs (requested, reviewed or assigned).
    Review,
    /// The viewer's own PRs.
    Mine,
    /// What automation did on its own (comments, approvals).
    Auto,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Today, Tab::Review, Tab::Mine, Tab::Auto];

    pub fn label(&self) -> &'static str {
        match self {
            Tab::Today => "今やること",
            Tab::Review => "レビュー依頼",
            Tab::Mine => "自分の PR",
            Tab::Auto => "自動で進めたもの",
        }
    }

    pub fn contains(&self, pr: &PullRequest) -> bool {
        match self {
            Tab::Today => pr.status.is_some_and(|s| s.needs_me()),
            Tab::Review => pr.kind != PrKind::Mine,
            Tab::Mine => pr.kind == PrKind::Mine,
            Tab::Auto => false,
        }
    }
}

/// Policies offered when adding a rule, most common first.
pub const RULE_POLICIES: [Policy; 4] = [
    Policy::CommentThenApprove,
    Policy::CommentOnly,
    Policy::ApproveAlways,
    Policy::Ask,
];

/// Days until a rule added from the TUI should be reviewed.
pub const RULE_REVIEW_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RuleStage {
    Target,
    Policy,
}

/// The two-step "add a rule for this PR" popup (key `R`).
#[derive(Debug, Clone)]
pub struct RuleDialog {
    pub pr_label: String,
    pub targets: Vec<RuleTarget>,
    pub stage: RuleStage,
    pub target: usize,
    pub policy: usize,
}

impl RuleDialog {
    pub fn for_pr(pr: &PullRequest) -> Option<Self> {
        if pr.kind != PrKind::Review {
            return None;
        }
        let mut targets = vec![
            RuleTarget::Author(pr.author().to_string()),
            RuleTarget::Repo(pr.repo().to_string()),
        ];
        targets.extend(pr.labels.iter().map(|l| RuleTarget::Label(l.name.clone())));
        Some(Self {
            pr_label: format!("{}#{}", pr.repo(), pr.number),
            targets,
            stage: RuleStage::Target,
            target: 0,
            policy: 0,
        })
    }

    fn len(&self) -> usize {
        match self.stage {
            RuleStage::Target => self.targets.len(),
            RuleStage::Policy => RULE_POLICIES.len(),
        }
    }

    fn cursor(&mut self) -> &mut usize {
        match self.stage {
            RuleStage::Target => &mut self.target,
            RuleStage::Policy => &mut self.policy,
        }
    }

    pub fn down(&mut self) {
        let max = self.len().saturating_sub(1);
        let c = self.cursor();
        *c = (*c + 1).min(max);
    }

    pub fn up(&mut self) {
        let c = self.cursor();
        *c = c.saturating_sub(1);
    }

    /// Enter: move to the policy step, or return the finished choice.
    pub fn confirm(&mut self) -> Option<(RuleTarget, Policy)> {
        match self.stage {
            RuleStage::Target => {
                self.stage = RuleStage::Policy;
                None
            }
            RuleStage::Policy => Some((
                self.targets[self.target].clone(),
                RULE_POLICIES[self.policy],
            )),
        }
    }
}

pub fn target_label(t: &RuleTarget) -> String {
    match t {
        RuleTarget::Author(v) => format!("この作者: {v}"),
        RuleTarget::Repo(v) => format!("このリポジトリ: {v}"),
        RuleTarget::Label(v) => format!("このラベル: {v}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Filter {
    All,
    Recent24h,
    Recent7d,
}

impl Filter {
    pub fn label(&self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Recent24h => "24h",
            Filter::Recent7d => "7d",
        }
    }

    pub fn next(&self) -> Self {
        match self {
            Filter::All => Filter::Recent24h,
            Filter::Recent24h => Filter::Recent7d,
            Filter::Recent7d => Filter::All,
        }
    }
}

pub struct App {
    pub prs: Vec<PullRequest>,
    pub selected: usize,
    pub last_updated: String,
    pub error: Option<String>,
    /// Non-fatal notices from the watcher (rules problems, expired rules).
    pub warnings: Vec<String>,
    /// One-off message from the last user action (e.g. a rule was added).
    pub notice: Option<String>,
    pub auto_actions: Vec<AutoAction>,
    pub rule_dialog: Option<RuleDialog>,
    /// "daemon" or "単体" (standalone), shown in the status bar.
    pub mode: &'static str,
    pub should_quit: bool,
    pub refreshing: bool,
    pub filter: Filter,
    /// Only PRs Claude has written a summary for (key `s`).
    pub summary_only: bool,
    pub tab: Tab,
    /// Manual action popup menu state.
    pub action_names: Vec<String>,
    pub show_action_menu: bool,
    pub action_selected: usize,
}

impl App {
    pub fn new() -> Self {
        Self {
            prs: Vec::new(),
            selected: 0,
            last_updated: "never".to_string(),
            error: None,
            warnings: Vec::new(),
            notice: None,
            auto_actions: Vec::new(),
            rule_dialog: None,
            mode: "",
            should_quit: false,
            refreshing: false,
            filter: Filter::All,
            summary_only: false,
            tab: Tab::Today,
            action_names: Vec::new(),
            show_action_menu: false,
            action_selected: 0,
        }
    }

    /// Open the manual action popup (no-op if there are no actions configured).
    pub fn open_action_menu(&mut self) {
        if !self.action_names.is_empty() {
            self.show_action_menu = true;
            self.action_selected = 0;
        }
    }

    pub fn close_action_menu(&mut self) {
        self.show_action_menu = false;
    }

    pub fn action_menu_next(&mut self) {
        let len = self.action_names.len();
        if len > 0 {
            self.action_selected = (self.action_selected + 1).min(len - 1);
        }
    }

    pub fn action_menu_prev(&mut self) {
        if self.action_selected > 0 {
            self.action_selected -= 1;
        }
    }

    pub fn update_prs(&mut self, prs: Vec<PullRequest>) {
        self.prs = prs;
        self.last_updated = Local::now().format("%H:%M:%S").to_string();
        self.error = None;
        self.refreshing = false;
        // Keep selection in bounds
        let len = self.row_count();
        if self.selected >= len {
            self.selected = len.saturating_sub(1);
        }
    }

    pub fn set_error(&mut self, err: String) {
        self.error = Some(err);
        self.last_updated = Local::now().format("%H:%M:%S").to_string();
        self.refreshing = false;
    }

    /// The time filter and the summary filter.
    fn passes_filters(&self, pr: &PullRequest) -> bool {
        self.in_time_window(pr)
            && (!self.summary_only || pr.verdict.as_ref().is_some_and(|v| v.has_summary()))
    }

    fn in_time_window(&self, pr: &PullRequest) -> bool {
        let max_hours = match self.filter {
            Filter::All => return true,
            Filter::Recent24h => 24,
            Filter::Recent7d => 24 * 7,
        };
        match pr.updated_at.parse::<DateTime<Utc>>() {
            Ok(dt) => Utc::now().signed_duration_since(dt).num_hours() < max_hours,
            Err(_) => true,
        }
    }

    /// PRs in `tab` that pass the time filter.
    pub fn count_in(&self, tab: Tab) -> usize {
        if tab == Tab::Auto {
            return self.auto_actions.len();
        }
        self.prs
            .iter()
            .filter(|pr| tab.contains(pr) && self.passes_filters(pr))
            .count()
    }

    /// The rows of the current tab: ones that need the viewer first, then by
    /// status, then most recently updated.
    pub fn filtered_prs(&self) -> Vec<&PullRequest> {
        let mut rows: Vec<&PullRequest> = self
            .prs
            .iter()
            .filter(|pr| self.tab.contains(pr) && self.passes_filters(pr))
            .collect();
        rows.sort_by_key(|pr| {
            (
                !pr.status.is_some_and(|s| s.needs_me()),
                pr.status.is_none(),
                pr.status,
                Reverse(pr.updated_at.clone()),
            )
        });
        rows
    }

    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.selected = 0;
    }

    fn row_count(&self) -> usize {
        if self.tab == Tab::Auto {
            self.auto_actions.len()
        } else {
            self.filtered_prs().len()
        }
    }

    pub fn next(&mut self) {
        let len = self.row_count();
        if len > 0 {
            self.selected = (self.selected + 1).min(len - 1);
        }
    }

    pub fn previous(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
        }
    }

    /// The selected PR. On the automation tab, the PR of the selected action
    /// if it is still listed.
    pub fn selected_pr(&self) -> Option<&PullRequest> {
        if self.tab == Tab::Auto {
            let a = self.auto_actions.get(self.selected)?;
            return self
                .prs
                .iter()
                .find(|p| p.repo() == a.repo && p.number == a.number);
        }
        self.filtered_prs().get(self.selected).copied()
    }

    pub fn open_rule_dialog(&mut self) {
        match self.selected_pr().map(RuleDialog::for_pr) {
            Some(Some(d)) => self.rule_dialog = Some(d),
            Some(None) => {
                self.notice = Some("ルールはレビュー依頼の PR にだけ付けられます".into());
            }
            None => {}
        }
    }

    pub fn toggle_filter(&mut self) {
        self.filter = self.filter.next();
        self.selected = 0;
    }

    pub fn toggle_summary_only(&mut self) {
        self.summary_only = !self.summary_only;
        self.selected = 0;
    }

    /// `All`, or `All + まとめあり`, for the status bar.
    pub fn filter_label(&self) -> String {
        if self.summary_only {
            format!("{} + まとめあり", self.filter.label())
        } else {
            self.filter.label().to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghrw_core::status::Status;

    fn pr(number: u64, kind: PrKind, status: Option<Status>, updated: &str) -> PullRequest {
        PullRequest {
            number,
            kind,
            status,
            updated_at: updated.to_string(),
            ..PullRequest::default()
        }
    }

    fn numbers(app: &App) -> Vec<u64> {
        app.filtered_prs().iter().map(|p| p.number).collect()
    }

    #[test]
    fn tabs_split_by_kind_and_sort_needs_me_first() {
        let mut app = App::new();
        app.update_prs(vec![
            pr(
                1,
                PrKind::Review,
                Some(Status::WaitingAuthor),
                "2026-12-20T03:00:00Z",
            ),
            pr(2, PrKind::Review, Some(Status::New), "2026-12-20T01:00:00Z"),
            pr(
                3,
                PrKind::Mine,
                Some(Status::CiFailed),
                "2026-12-20T02:00:00Z",
            ),
            pr(4, PrKind::Mine, Some(Status::Draft), "2026-12-20T04:00:00Z"),
            pr(5, PrKind::Assignee, None, "2026-12-20T05:00:00Z"),
            pr(
                6,
                PrKind::Review,
                Some(Status::Rereview),
                "2026-12-20T06:00:00Z",
            ),
        ]);
        assert_eq!(numbers(&app), vec![2, 6, 3], "today: needs-me only");
        app.set_tab(Tab::Review);
        assert_eq!(numbers(&app), vec![2, 6, 1, 5]);
        app.set_tab(Tab::Mine);
        assert_eq!(numbers(&app), vec![3, 4]);
        assert_eq!(app.count_in(Tab::Today), 3);
    }

    #[test]
    fn summary_only_keeps_prs_with_a_finished_review() {
        use ghrw_core::verdict::{Verdict, VerdictState};
        let with = |n: u64, state: Option<VerdictState>| {
            let mut p = pr(
                n,
                PrKind::Review,
                Some(Status::Decide),
                "2026-12-20T01:00:00Z",
            );
            p.verdict = state.map(|state| Verdict {
                state,
                ..Verdict::default()
            });
            p
        };
        let mut app = App::new();
        app.update_prs(vec![
            with(1, Some(VerdictState::Done)),
            with(2, Some(VerdictState::Reviewing)),
            with(3, None),
            with(4, Some(VerdictState::Skipped)),
        ]);
        app.set_tab(Tab::Review);
        assert_eq!(app.count_in(Tab::Review), 4);
        app.toggle_summary_only();
        assert_eq!(numbers(&app), vec![1, 4]);
        assert_eq!(app.count_in(Tab::Review), 2);
        assert_eq!(app.filter_label(), "All + まとめあり");
        app.toggle_summary_only();
        assert_eq!(app.count_in(Tab::Review), 4);
    }

    #[test]
    fn rule_dialog_walks_target_then_policy() {
        let mut p = pr(1, PrKind::Review, None, "");
        p.author.login = "alice".into();
        p.repository.name_with_owner = "o/r".into();
        p.labels = vec![ghrw_core::github::LabelInfo {
            name: "yolo".into(),
            color: String::new(),
        }];
        let mut d = RuleDialog::for_pr(&p).unwrap();
        assert_eq!(d.targets.len(), 3);
        d.down();
        d.down();
        d.down();
        assert_eq!(d.target, 2, "clamped to the last target");
        assert!(d.confirm().is_none());
        d.down();
        let (target, policy) = d.confirm().unwrap();
        assert_eq!(target, RuleTarget::Label("yolo".into()));
        assert_eq!(policy, Policy::CommentOnly);
        assert!(RuleDialog::for_pr(&pr(2, PrKind::Mine, None, "")).is_none());
    }

    #[test]
    fn auto_tab_lists_actions() {
        let mut app = App::new();
        app.auto_actions = vec![AutoAction {
            repo: "o/r".into(),
            number: 9,
            ..AutoAction::default()
        }];
        let mut listed = pr(9, PrKind::Review, Some(Status::Approved), "");
        listed.repository.name_with_owner = "o/r".into();
        app.update_prs(vec![listed]);
        app.set_tab(Tab::Auto);
        assert_eq!(app.count_in(Tab::Auto), 1);
        assert_eq!(app.selected_pr().map(|p| p.number), Some(9));
    }

    #[test]
    fn same_status_sorts_by_most_recent() {
        let mut app = App::new();
        app.update_prs(vec![
            pr(1, PrKind::Review, Some(Status::New), "2026-12-20T01:00:00Z"),
            pr(2, PrKind::Review, Some(Status::New), "2026-12-20T02:00:00Z"),
        ]);
        assert_eq!(numbers(&app), vec![2, 1]);
    }
}
