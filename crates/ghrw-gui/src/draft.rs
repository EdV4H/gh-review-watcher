//! Sending a summary's findings as one review with inline comments: which
//! ones, and what goes to the daemon. The same rules as the macOS app's
//! `InlineDraft.swift`.

use crate::detail::summary_is_stale;
use ghrw_proto::{Finding, InlineComment, Pr, ReviewDraft, Verdict};

/// Review events, with their labels.
pub const EVENTS: [(&str, &str); 3] = [
    ("COMMENT", "コメント"),
    ("REQUEST_CHANGES", "変更依頼"),
    ("APPROVE", "Approve"),
];

/// Whether the findings of this PR can go out as inline comments.
/// `has_submit_review`: the daemon has a `[submit_review]`.
pub fn can_inline(pr: &Pr, has_submit_review: bool) -> bool {
    has_submit_review
        && pr.kind == "review"
        && !summary_is_stale(pr)
        && pr
            .verdict
            .as_ref()
            .is_some_and(|v| v.state == "done" && !v.findings.is_empty())
}

/// The choices on the inline screen. The texts are kept by the editors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// The verdict's `reviewed_sha`; the comments' lines are in it.
    pub sha: String,
    pub picked: Vec<bool>,
    /// One of [`EVENTS`].
    pub event: &'static str,
}

impl Draft {
    /// must and want start picked, nit does not. The event follows the
    /// verdict: changes requested when there is a must.
    pub fn of(v: &Verdict) -> Self {
        Draft {
            sha: v.reviewed_sha.clone(),
            picked: v.findings.iter().map(|f| f.severity != "nit").collect(),
            event: if v.must > 0 {
                "REQUEST_CHANGES"
            } else {
                "COMMENT"
            },
        }
    }

    pub fn is_picked(&self, i: usize) -> bool {
        self.picked.get(i).copied().unwrap_or(false)
    }

    /// `texts` go with `findings`.
    pub fn review(&self, findings: &[Finding], texts: &[String], body: String) -> ReviewDraft {
        let comments = findings
            .iter()
            .zip(texts)
            .enumerate()
            .filter(|(i, (f, _))| self.is_picked(*i) && has_place(f))
            .map(|(_, (f, text))| InlineComment {
                path: f.path.clone(),
                line_start: f.line_start,
                line_end: f.line_end,
                body: text.clone(),
            })
            .collect();
        ReviewDraft {
            sha: self.sha.clone(),
            event: self.event.to_string(),
            body,
            comments,
        }
    }
}

/// A comment needs a file and a line to go to.
pub fn has_place(f: &Finding) -> bool {
    !f.path.is_empty() && f.line_start > 0
}

/// Something the daemon will take: a comment, a body or an approval.
pub fn can_send(review: &ReviewDraft) -> bool {
    if review.comments.iter().any(|c| c.body.trim().is_empty()) {
        return false;
    }
    !review.comments.is_empty() || review.event == "APPROVE" || !review.body.trim().is_empty()
}

/// The text an inline comment starts from; the viewer can edit it.
pub fn inline_body(f: &Finding) -> String {
    let color = match f.severity.as_str() {
        "must" => "red",
        "want" => "orange",
        _ => "lightgrey",
    };
    let s = &f.severity;
    let mut lines = vec![format!(
        "![{s}](https://img.shields.io/badge/review-{s}-{color}.svg) **{}**",
        f.title
    )];
    for (label, part) in [
        ("問題", &f.problem),
        ("影響", &f.impact),
        ("提案", &f.suggestion),
    ] {
        if !part.is_empty() {
            lines.push(format!("- **{label}**: {part}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(severity: &str, path: &str, line: u32) -> Finding {
        Finding {
            severity: severity.into(),
            title: "題".into(),
            path: path.into(),
            line_start: line,
            problem: "p".into(),
            suggestion: "s".into(),
            ..Finding::default()
        }
    }

    fn verdict() -> Verdict {
        Verdict {
            state: "done".into(),
            reviewed_sha: "h".into(),
            must: 1,
            findings: vec![
                finding("must", "a.rs", 3),
                finding("want", "", 0),
                finding("nit", "b.rs", 1),
            ],
            ..Verdict::default()
        }
    }

    fn texts(v: &Verdict) -> Vec<String> {
        v.findings.iter().map(inline_body).collect()
    }

    #[test]
    fn starts_from_the_verdict() {
        let mut v = verdict();
        let d = Draft::of(&v);
        assert_eq!(d.picked, [true, true, false]);
        assert_eq!(d.event, "REQUEST_CHANGES");
        v.must = 0;
        assert_eq!(Draft::of(&v).event, "COMMENT");
    }

    #[test]
    fn sends_picked_findings_that_have_a_line() {
        let v = verdict();
        let mut d = Draft::of(&v);
        let r = d.review(&v.findings, &texts(&v), "本文".into());
        assert_eq!(r.sha, "h");
        assert_eq!(r.comments.len(), 1, "one has no line, one is not picked");
        assert_eq!(
            r.comments[0].body,
            "![must](https://img.shields.io/badge/review-must-red.svg) **題**\n- **問題**: p\n- **提案**: s"
        );
        d.picked[2] = true;
        let r = d.review(&v.findings, &texts(&v), String::new());
        assert_eq!(r.comments.len(), 2);
    }

    #[test]
    fn knows_what_the_daemon_refuses() {
        let v = verdict();
        let mut d = Draft::of(&v);
        let send = |d: &Draft, text: &str, body: &str| {
            let texts = vec![text.to_string(); 3];
            can_send(&d.review(&v.findings, &texts, body.into()))
        };
        assert!(send(&d, "x", ""));
        assert!(!send(&d, "  ", "body"), "an empty comment");
        d.picked = vec![false; 3];
        assert!(!send(&d, "x", " \n"));
        assert!(send(&d, "x", "body"));
        d.event = "APPROVE";
        assert!(send(&d, "x", ""));
    }

    #[test]
    fn only_a_current_review_can_go_inline() {
        let mut pr = Pr {
            kind: "review".into(),
            head_sha: "h".into(),
            verdict: Some(verdict()),
            ..Pr::default()
        };
        assert!(can_inline(&pr, true));
        assert!(!can_inline(&pr, false));
        pr.head_sha = "newer".into();
        assert!(!can_inline(&pr, true));
        pr.head_sha = "h".into();
        pr.kind = "mine".into();
        assert!(!can_inline(&pr, true));
    }
}
