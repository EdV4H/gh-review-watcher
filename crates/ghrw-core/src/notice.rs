//! What to tell the user about an event. The macOS app has the same rules in
//! `gui/macos/Sources/GhrwKit/Board.swift` (`notice(for:)`).

use ghrw_proto::Event;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// Opened when the notification is clicked.
    pub url: String,
}

/// A notification for `event`, or `None` when it needs no attention.
pub fn notice(event: &Event) -> Option<Notice> {
    match event {
        Event::NewPr { pr } => Some(Notice {
            title: format!("レビュー依頼: {}#{}", pr.repo, pr.number),
            body: format!("{}（{}）", pr.title, pr.author),
            url: pr.url.clone(),
        }),
        Event::StatusChanged { pr, .. } if pr.needs_me => {
            let label = pr
                .status_label
                .as_deref()
                .or(pr.status.as_deref())
                .unwrap_or_default();
            let side = if pr.kind == "mine" {
                "自分の PR"
            } else {
                "レビュー"
            };
            Some(Notice {
                title: format!("{label}: {}#{}", pr.repo, pr.number),
                body: format!("{side} · {}", pr.title),
                url: pr.url.clone(),
            })
        }
        Event::AutoAction { action: a } => Some(Notice {
            title: format!("自動で {}: {}#{}", a.action, a.repo, a.number),
            body: if a.note.is_empty() {
                format!("方針 {}（{}）", a.policy, a.rule)
            } else {
                a.note.clone()
            },
            url: format!("https://github.com/{}/pull/{}", a.repo, a.number),
        }),
        Event::StatusChanged { .. } | Event::Removed { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghrw_proto::{AutoAction, Pr};

    fn mine() -> Pr {
        Pr {
            repo: "o/r".into(),
            number: 1,
            title: "t".into(),
            author: "alice".into(),
            url: "u".into(),
            kind: "mine".into(),
            status: Some("ci_failed".into()),
            status_label: Some("CI 失敗".into()),
            needs_me: true,
            ..Pr::default()
        }
    }

    fn changed(pr: Pr) -> Event {
        Event::StatusChanged {
            pr,
            from: None,
            to: None,
        }
    }

    #[test]
    fn tells_what_needs_the_user() {
        let n = notice(&changed(mine())).unwrap();
        assert_eq!(n.title, "CI 失敗: o/r#1");
        assert_eq!(n.body, "自分の PR · t");
        assert_eq!(n.url, "u");
        let n = notice(&Event::NewPr { pr: mine() }).unwrap();
        assert_eq!(n.title, "レビュー依頼: o/r#1");
        assert_eq!(n.body, "t（alice）");

        let waiting = Pr {
            needs_me: false,
            ..mine()
        };
        assert_eq!(notice(&changed(waiting)), None);
        assert_eq!(notice(&Event::Removed { pr: mine() }), None);
    }

    #[test]
    fn tells_what_automation_did() {
        let action = AutoAction {
            repo: "o/r".into(),
            number: 2,
            action: "approve".into(),
            policy: "comment_then_approve".into(),
            rule: "team".into(),
            ..AutoAction::default()
        };
        let n = notice(&Event::AutoAction {
            action: action.clone(),
        })
        .unwrap();
        assert_eq!(n.title, "自動で approve: o/r#2");
        assert_eq!(n.body, "方針 comment_then_approve（team）");
        assert_eq!(n.url, "https://github.com/o/r/pull/2");
        let noted = AutoAction {
            note: "must=0".into(),
            ..action
        };
        assert_eq!(
            notice(&Event::AutoAction { action: noted }).unwrap().body,
            "must=0"
        );
    }
}
