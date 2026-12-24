//! Conversion between core types and the client protocol ([`ghrw_proto`]).

use crate::github::{About, AuthorInfo, LabelInfo, PrDetail, PrKind, PullRequest, RepoInfo};
use crate::rules::{Policy, RuleMatch, RuleTarget};
use crate::status::Status;
use crate::store::AutoAction;
use crate::verdict::{Finding, Verdict, VerdictState};
use ghrw_proto as proto;

pub fn pr_to_wire(pr: &PullRequest) -> proto::Pr {
    proto::Pr {
        repo: pr.repo().to_string(),
        number: pr.number,
        title: pr.title.clone(),
        author: pr.author().to_string(),
        url: pr.url.clone(),
        updated_at: pr.updated_at.clone(),
        labels: pr.labels.iter().map(|l| l.name.clone()).collect(),
        kind: pr.kind.id().to_string(),
        status: pr.status.map(|s| s.id().to_string()),
        status_label: pr.status.map(|s| s.label().to_string()),
        needs_me: pr.status.is_some_and(|s| s.needs_me()),
        review_requested: pr.review_requested,
        assigned: pr.assigned,
        head_sha: pr.detail.head_sha.clone(),
        policy: pr.policy.map(|p| p.id().to_string()),
        policy_label: pr.policy.map(|p| p.label().to_string()),
        rule: pr.rule.as_ref().map(|r| proto::RuleRef {
            id: r.id.clone(),
            guard: r.guard,
            expired: r.expired,
        }),
        verdict: pr.verdict.as_ref().map(|v| proto::Verdict {
            state: v.state.id().to_string(),
            reviewed_sha: v.reviewed_sha.clone(),
            must: v.must,
            want: v.want,
            nit: v.nit,
            recommend: v.recommend.clone(),
            report: v.report.clone(),
            summary: v.summary.clone(),
            findings: v.findings.iter().map(finding_to_wire).collect(),
        }),
        actions: Vec::new(),
        recommended_action: None,
        summary_action: None,
        auto_merge: pr.detail.auto_merge.clone(),
        running: Vec::new(),
        about: pr.detail.about.as_ref().map(|a| proto::About {
            body: a.body.clone(),
            base: a.base.clone(),
            head: a.head.clone(),
            additions: a.additions,
            deletions: a.deletions,
            changed_files: a.changed_files,
            files: pr.detail.files.clone(),
        }),
    }
}

fn finding_to_wire(f: &Finding) -> proto::Finding {
    proto::Finding {
        severity: f.severity.clone(),
        title: f.title.clone(),
        path: f.path.clone(),
        line_start: f.line_start,
        line_end: f.line_end,
        problem: f.problem.clone(),
        impact: f.impact.clone(),
        suggestion: f.suggestion.clone(),
    }
}

fn finding_from_wire(f: &proto::Finding) -> Finding {
    Finding {
        severity: f.severity.clone(),
        title: f.title.clone(),
        path: f.path.clone(),
        line_start: f.line_start,
        line_end: f.line_end,
        problem: f.problem.clone(),
        impact: f.impact.clone(),
        suggestion: f.suggestion.clone(),
    }
}

fn kind_from_id(id: &str) -> PrKind {
    match id {
        "mine" => PrKind::Mine,
        "assigned" => PrKind::Assignee,
        _ => PrKind::Review,
    }
}

/// Rebuild a core PR from the wire form, for clients written against the
/// core types (the TUI). Fields the wire form does not carry stay default.
pub fn pr_from_wire(p: &proto::Pr) -> PullRequest {
    PullRequest {
        repository: RepoInfo {
            name_with_owner: p.repo.clone(),
        },
        number: p.number,
        title: p.title.clone(),
        author: AuthorInfo {
            login: p.author.clone(),
        },
        updated_at: p.updated_at.clone(),
        url: p.url.clone(),
        labels: p
            .labels
            .iter()
            .map(|n| LabelInfo {
                name: n.clone(),
                color: String::new(),
            })
            .collect(),
        kind: kind_from_id(&p.kind),
        review_requested: p.review_requested,
        assigned: p.assigned,
        status: p.status.as_deref().and_then(Status::from_id),
        policy: p.policy.as_deref().and_then(Policy::from_id),
        rule: p.rule.as_ref().map(|r| RuleMatch {
            id: r.id.clone(),
            guard: r.guard,
            expired: r.expired,
        }),
        verdict: p.verdict.as_ref().map(|v| Verdict {
            state: match v.state.as_str() {
                "reviewing" => VerdictState::Reviewing,
                "skipped" => VerdictState::Skipped,
                _ => VerdictState::Done,
            },
            reviewed_sha: v.reviewed_sha.clone(),
            must: v.must,
            want: v.want,
            nit: v.nit,
            recommend: v.recommend.clone(),
            report: v.report.clone(),
            summary: v.summary.clone(),
            findings: v.findings.iter().map(finding_from_wire).collect(),
        }),
        detail: PrDetail {
            head_sha: p.head_sha.clone(),
            auto_merge: p.auto_merge.clone(),
            files: p
                .about
                .as_ref()
                .map(|a| a.files.clone())
                .unwrap_or_default(),
            about: p.about.as_ref().map(|a| About {
                body: a.body.clone(),
                base: a.base.clone(),
                head: a.head.clone(),
                additions: a.additions,
                deletions: a.deletions,
                changed_files: a.changed_files,
            }),
            ..PrDetail::default()
        },
    }
}

pub fn action_to_wire(a: &AutoAction) -> proto::AutoAction {
    proto::AutoAction {
        at: a.at.clone(),
        repo: a.repo.clone(),
        number: a.number,
        action: a.action.clone(),
        policy: a.policy.clone(),
        rule: a.rule.clone(),
        sha: a.sha.clone(),
        note: a.note.clone(),
    }
}

pub fn action_from_wire(a: &proto::AutoAction) -> AutoAction {
    AutoAction {
        at: a.at.clone(),
        repo: a.repo.clone(),
        number: a.number,
        action: a.action.clone(),
        policy: a.policy.clone(),
        rule: a.rule.clone(),
        sha: a.sha.clone(),
        note: a.note.clone(),
    }
}

pub fn target_to_wire(t: &RuleTarget) -> proto::RuleTarget {
    match t {
        RuleTarget::Author(v) => proto::RuleTarget::Author(v.clone()),
        RuleTarget::Repo(v) => proto::RuleTarget::Repo(v.clone()),
        RuleTarget::Label(v) => proto::RuleTarget::Label(v.clone()),
    }
}

pub fn target_from_wire(t: &proto::RuleTarget) -> RuleTarget {
    match t {
        proto::RuleTarget::Author(v) => RuleTarget::Author(v.clone()),
        proto::RuleTarget::Repo(v) => RuleTarget::Repo(v.clone()),
        proto::RuleTarget::Label(v) => RuleTarget::Label(v.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pr_survives_a_round_trip_for_what_clients_use() {
        let pr = PullRequest {
            repository: RepoInfo {
                name_with_owner: "o/r".into(),
            },
            number: 3,
            title: "t".into(),
            author: AuthorInfo {
                login: "alice".into(),
            },
            labels: vec![LabelInfo {
                name: "yolo".into(),
                color: "fff".into(),
            }],
            kind: PrKind::Review,
            review_requested: true,
            status: Some(Status::Decide),
            policy: Some(Policy::CommentOnly),
            rule: Some(RuleMatch {
                id: "r".into(),
                guard: false,
                expired: true,
            }),
            verdict: Some(Verdict {
                state: VerdictState::Done,
                reviewed_sha: "s".into(),
                must: 1,
                ..Verdict::default()
            }),
            detail: PrDetail {
                head_sha: "s".into(),
                auto_merge: Some("SQUASH".into()),
                files: vec!["src/a.rs".into()],
                about: Some(About {
                    body: "## 背景".into(),
                    base: "main".into(),
                    additions: 3,
                    ..About::default()
                }),
                ..PrDetail::default()
            },
            ..PullRequest::default()
        };
        let wire = pr_to_wire(&pr);
        assert!(wire.needs_me);
        assert_eq!(wire.status_label.as_deref(), Some("要判断"));
        let back = pr_from_wire(&wire);
        assert_eq!(back.kind, pr.kind);
        assert_eq!(back.status, pr.status);
        assert_eq!(back.policy, pr.policy);
        assert_eq!(back.rule, pr.rule);
        assert_eq!(back.verdict, pr.verdict);
        assert_eq!(back.labels[0].name, "yolo");
        assert_eq!(back.detail.head_sha, "s");
        assert_eq!(back.detail.auto_merge.as_deref(), Some("SQUASH"));
        assert_eq!(back.detail.files, pr.detail.files);
        assert_eq!(back.detail.about, pr.detail.about);
    }

    #[test]
    fn targets_round_trip() {
        for t in [
            RuleTarget::Author("a".into()),
            RuleTarget::Repo("o/r".into()),
            RuleTarget::Label("l".into()),
        ] {
            assert_eq!(target_from_wire(&target_to_wire(&t)), t);
        }
    }
}
