//! What the summary screen says about one PR and what it offers to do. The
//! same rules as the macOS app's `PrCommands.swift` and `Protocol.swift`.

use ghrw_core::rules::Policy;
use ghrw_proto::{Finding, Pr, RuleTarget, Verdict, SUBMIT_REVIEW};

/// The PR got commits after the review.
pub fn summary_is_stale(pr: &Pr) -> bool {
    pr.verdict.as_ref().is_some_and(|v| {
        !v.reviewed_sha.is_empty() && !pr.head_sha.is_empty() && v.reviewed_sha != pr.head_sha
    })
}

/// The action that makes the summary, when there is none for this head.
fn needed_summary_action(pr: &Pr) -> Option<&str> {
    if let Some(v) = &pr.verdict {
        if v.state == "reviewing" || !summary_is_stale(pr) {
            return None;
        }
    }
    pr.summary_action.as_deref()
}

/// What the summary screen's main button does, and what its menu holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Commands {
    /// The obvious next step: what the verdict recommends, or making a
    /// summary when there is none. `None` when nothing stands out, so that a
    /// stray click runs nothing.
    pub primary: Option<String>,
    /// `primary` is what the verdict recommends.
    pub recommended: bool,
    pub others: Vec<String>,
}

impl Commands {
    /// `None` when there is nothing to do with the PR.
    pub fn of(pr: &Pr) -> Option<Commands> {
        if pr.actions.is_empty() {
            return None;
        }
        let usable =
            |name: Option<&str>| name.and_then(|n| pr.actions.iter().find(|a| *a == n).cloned());
        let recommended = usable(pr.recommended_action.as_deref());
        let is_recommended = recommended.is_some();
        let primary = recommended.or_else(|| usable(needed_summary_action(pr)));
        Some(Commands {
            others: pr
                .actions
                .iter()
                .filter(|a| Some(*a) != primary.as_ref())
                .cloned()
                .collect(),
            primary,
            recommended: is_recommended,
        })
    }
}

/// How bad the findings are, for the colour of the summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Caution,
    Warning,
    Note,
}

pub fn tone(v: &Verdict) -> Tone {
    match (v.must, v.want) {
        (0, 0) => Tone::Note,
        (0, _) => Tone::Warning,
        _ => Tone::Caution,
    }
}

/// `src/a.rs:10-12`
pub fn location(f: &Finding) -> String {
    match f.line_end {
        _ if f.line_start == 0 => f.path.clone(),
        Some(end) if end > f.line_start => format!("{}:{}-{end}", f.path, f.line_start),
        _ => format!("{}:{}", f.path, f.line_start),
    }
}

/// The finding's lines on GitHub, at the commit that was reviewed.
pub fn permalink(f: &Finding, repo: &str, sha: &str) -> Option<String> {
    if f.path.is_empty() || sha.is_empty() {
        return None;
    }
    let mut path = String::new();
    for b in f.path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            path.push(b as char);
        } else {
            path.push_str(&format!("%{b:02X}"));
        }
    }
    let mut url = format!("https://github.com/{repo}/blob/{sha}/{path}");
    if f.line_start > 0 {
        url.push_str(&format!("#L{}", f.line_start));
        if let Some(end) = f.line_end.filter(|e| *e > f.line_start) {
            url.push_str(&format!("-L{end}"));
        }
    }
    Some(url)
}

/// What runs on the PR now; `None` when nothing does.
pub fn running_text(pr: &Pr) -> Option<String> {
    if pr.running.is_empty() {
        return None;
    }
    let names: Vec<String> = pr
        .running
        .iter()
        .map(|n| {
            if n == SUBMIT_REVIEW {
                "レビューの送信".to_string()
            } else {
                format!("「{n}」")
            }
        })
        .collect();
    Some(format!("{}を実行中…", names.join("、")))
}

/// Policies offered when adding a rule, in the TUI's order.
pub const RULE_POLICIES: [(Policy, &str); 4] = [
    (Policy::CommentThenApprove, "自動（指摘が無ければ Approve）"),
    (Policy::CommentOnly, "コメントのみ"),
    (Policy::ApproveAlways, "常に Approve"),
    (Policy::Ask, "確認（自動にしない）"),
];

/// Days until a rule added here should be looked at again.
pub const RULE_REVIEW_DAYS: i64 = 30;

/// What a rule made from this PR can match on. Own PRs take no rules.
pub fn rule_targets(pr: &Pr) -> Vec<RuleTarget> {
    if pr.kind == "mine" {
        return vec![];
    }
    let mut targets = vec![
        RuleTarget::Author(pr.author.clone()),
        RuleTarget::Repo(pr.repo.clone()),
    ];
    targets.extend(pr.labels.iter().cloned().map(RuleTarget::Label));
    targets
}

pub fn target_label(t: &RuleTarget) -> String {
    match t {
        RuleTarget::Author(a) => format!("この作者（{a}）"),
        RuleTarget::Repo(r) => format!("このリポジトリ（{r}）"),
        RuleTarget::Label(l) => format!("このラベル（{l}）"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(actions: &[&str], recommended: Option<&str>, verdict: Option<Verdict>) -> Pr {
        Pr {
            head_sha: "h".into(),
            actions: actions.iter().map(|a| a.to_string()).collect(),
            recommended_action: recommended.map(String::from),
            summary_action: Some("まとめを作る".into()),
            verdict,
            ..Pr::default()
        }
    }

    fn done(sha: &str) -> Option<Verdict> {
        Some(Verdict {
            state: "done".into(),
            reviewed_sha: sha.into(),
            ..Verdict::default()
        })
    }

    #[test]
    fn the_recommended_action_leads() {
        let all = ["Rebase", "まとめを作る", "Approve"];
        let c = Commands::of(&pr(&all, Some("Approve"), done("h"))).unwrap();
        assert_eq!(c.primary.as_deref(), Some("Approve"));
        assert!(c.recommended);
        assert_eq!(c.others, ["Rebase", "まとめを作る"]);
    }

    #[test]
    fn without_a_summary_making_one_leads() {
        for verdict in [None, done("older")] {
            let c = Commands::of(&pr(&["Rebase", "まとめを作る"], None, verdict)).unwrap();
            assert_eq!(c.primary.as_deref(), Some("まとめを作る"));
            assert!(!c.recommended);
            assert_eq!(c.others, ["Rebase"]);
        }
    }

    #[test]
    fn nothing_obvious_only_opens_the_menu() {
        let c = Commands::of(&pr(&["Rebase", "まとめを作る"], None, done("h"))).unwrap();
        assert_eq!(c.primary, None);
        assert_eq!(c.others.len(), 2);
        let gone = Commands::of(&pr(&["Rebase"], Some("gone"), None)).unwrap();
        assert_eq!(gone.primary, None);
        assert_eq!(Commands::of(&pr(&[], Some("gone"), None)), None);
    }

    #[test]
    fn findings_point_at_their_lines() {
        let mut f = Finding {
            path: "src/日本 語.rs".into(),
            line_start: 10,
            line_end: Some(12),
            ..Finding::default()
        };
        assert_eq!(location(&f), "src/日本 語.rs:10-12");
        assert_eq!(
            permalink(&f, "o/r", "abc").unwrap(),
            "https://github.com/o/r/blob/abc/src/%E6%97%A5%E6%9C%AC%20%E8%AA%9E.rs#L10-L12"
        );
        f.path = "a.rs".into();
        f.line_end = Some(10);
        assert_eq!(location(&f), "a.rs:10");
        f.line_start = 0;
        assert_eq!(location(&f), "a.rs");
        assert_eq!(
            permalink(&f, "o/r", "abc").unwrap(),
            "https://github.com/o/r/blob/abc/a.rs"
        );
        assert_eq!(permalink(&f, "o/r", ""), None);
    }

    #[test]
    fn rules_can_match_what_the_pr_has() {
        let mut p = pr(&[], None, None);
        p.author = "alice".into();
        p.repo = "acme/web".into();
        p.labels = vec!["bug".into()];
        let labels: Vec<_> = rule_targets(&p).iter().map(target_label).collect();
        assert_eq!(
            labels,
            [
                "この作者（alice）",
                "このリポジトリ（acme/web）",
                "このラベル（bug）"
            ]
        );
        p.kind = "mine".into();
        assert!(rule_targets(&p).is_empty());
    }
}
