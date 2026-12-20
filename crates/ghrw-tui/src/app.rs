use chrono::{DateTime, Local, Utc};
use ghrw_core::github::{PrKind, PullRequest};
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
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Today, Tab::Review, Tab::Mine];

    pub fn label(&self) -> &'static str {
        match self {
            Tab::Today => "今やること",
            Tab::Review => "レビュー依頼",
            Tab::Mine => "自分の PR",
        }
    }

    pub fn contains(&self, pr: &PullRequest) -> bool {
        match self {
            Tab::Today => pr.status.is_some_and(|s| s.needs_me()),
            Tab::Review => pr.kind != PrKind::Mine,
            Tab::Mine => pr.kind == PrKind::Mine,
        }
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
    pub should_quit: bool,
    pub refreshing: bool,
    pub filter: Filter,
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
            should_quit: false,
            refreshing: false,
            filter: Filter::All,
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
        let len = self.filtered_prs().len();
        if self.selected >= len {
            self.selected = len.saturating_sub(1);
        }
    }

    pub fn set_error(&mut self, err: String) {
        self.error = Some(err);
        self.last_updated = Local::now().format("%H:%M:%S").to_string();
        self.refreshing = false;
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
        self.prs
            .iter()
            .filter(|pr| tab.contains(pr) && self.in_time_window(pr))
            .count()
    }

    /// The rows of the current tab: ones that need the viewer first, then by
    /// status, then most recently updated.
    pub fn filtered_prs(&self) -> Vec<&PullRequest> {
        let mut rows: Vec<&PullRequest> = self
            .prs
            .iter()
            .filter(|pr| self.tab.contains(pr) && self.in_time_window(pr))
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

    pub fn next(&mut self) {
        let len = self.filtered_prs().len();
        if len > 0 {
            self.selected = (self.selected + 1).min(len - 1);
        }
    }

    pub fn previous(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
        }
    }

    pub fn selected_pr(&self) -> Option<&PullRequest> {
        self.filtered_prs().get(self.selected).copied()
    }

    pub fn toggle_filter(&mut self) {
        self.filter = self.filter.next();
        self.selected = 0;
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
    fn same_status_sorts_by_most_recent() {
        let mut app = App::new();
        app.update_prs(vec![
            pr(1, PrKind::Review, Some(Status::New), "2026-12-20T01:00:00Z"),
            pr(2, PrKind::Review, Some(Status::New), "2026-12-20T02:00:00Z"),
        ]);
        assert_eq!(numbers(&app), vec![2, 1]);
    }
}
