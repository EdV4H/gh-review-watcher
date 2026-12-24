//! Deciding a PR's status from what one poll fetched.
//!
//! [`classify`] is a pure function of the PR and the viewer's login. Ids
//! ([`Status::id`]) are what configs and hooks use; labels are for display.
//!
//! Review-side PRs that still need a review are refined by the automation
//! policy and Claude's verdict ([`crate::verdict`]): `auto` when a rule lets
//! automation proceed, `reviewing` while Claude reviews, and `decide` once a
//! verdict for the current head is in. So [`classify`] must run after
//! [`crate::rules::Rules::apply`] and after the verdict is attached.

use crate::github::{PrKind, PullRequest};
use crate::rules::Policy;
use crate::verdict::VerdictState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Status {
    // Review requests (someone else's PR).
    /// Requested and the viewer has not reviewed yet.
    New,
    /// Reviewed before, and either re-requested or pushed to since.
    Rereview,
    /// Claude's verdict for the current head is in; the viewer decides.
    Decide,
    /// Claude is reviewing (the hook wrote `state = "reviewing"`).
    Reviewing,
    /// A rule lets automation proceed without asking.
    Auto,
    /// The viewer's latest review is a comment or change request and nothing
    /// was pushed since.
    WaitingAuthor,
    /// The viewer approved the current head.
    Approved,
    /// The viewer let this head go without a review (見送り).
    Skipped,

    // The viewer's own PRs.
    /// A reviewer asked for changes on the current head, or an unresolved
    /// thread ends with someone else's comment.
    Action,
    /// The head commit's checks failed.
    CiFailed,
    /// Merge conflict with the base branch.
    Conflict,
    /// Approved and checks pass (or there are none).
    Ready,
    /// Waiting for (more) approvals or for checks to finish.
    WaitingReview,
    Draft,
}

impl Status {
    pub fn id(&self) -> &'static str {
        match self {
            Status::New => "new",
            Status::Rereview => "rereview",
            Status::Decide => "decide",
            Status::Reviewing => "reviewing",
            Status::Auto => "auto",
            Status::WaitingAuthor => "waiting_author",
            Status::Approved => "approved",
            Status::Skipped => "skipped",
            Status::Action => "action",
            Status::CiFailed => "ci_failed",
            Status::Conflict => "conflict",
            Status::Ready => "ready",
            Status::WaitingReview => "waiting_review",
            Status::Draft => "draft",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Status::New => "新着",
            Status::Rereview => "再レビュー",
            Status::Decide => "要判断",
            Status::Reviewing => "レビュー中",
            Status::Auto => "自動進行中",
            Status::WaitingAuthor => "作者待ち",
            Status::Approved => "Approve 済み",
            Status::Skipped => "見送り",
            Status::Action => "要対応",
            Status::CiFailed => "CI 失敗",
            Status::Conflict => "コンフリクト",
            Status::Ready => "マージ待ち",
            Status::WaitingReview => "レビュー待ち",
            Status::Draft => "下書き",
        }
    }

    /// The ball is in the viewer's court. These make up the "今やること" tab.
    pub fn needs_me(&self) -> bool {
        matches!(
            self,
            Status::New
                | Status::Rereview
                | Status::Decide
                | Status::Action
                | Status::CiFailed
                | Status::Conflict
        )
    }

    pub fn from_id(id: &str) -> Option<Status> {
        ALL.iter().copied().find(|s| s.id() == id)
    }
}

pub const ALL: [Status; 14] = [
    Status::New,
    Status::Rereview,
    Status::Decide,
    Status::Reviewing,
    Status::Auto,
    Status::WaitingAuthor,
    Status::Approved,
    Status::Skipped,
    Status::Action,
    Status::CiFailed,
    Status::Conflict,
    Status::Ready,
    Status::WaitingReview,
    Status::Draft,
];

fn is(login: &str, other: &str) -> bool {
    login.eq_ignore_ascii_case(other)
}

/// Decide the status of `pr` for the viewer `login`. `None` for PRs that are
/// only assigned, which have no status of their own.
pub fn classify(pr: &PullRequest, login: &str) -> Option<Status> {
    match pr.kind {
        PrKind::Review => Some(classify_review(pr, login)),
        PrKind::Mine => Some(classify_mine(pr, login)),
        PrKind::Assignee => None,
    }
}

fn classify_review(pr: &PullRequest, login: &str) -> Status {
    let base = classify_review_base(pr, login);
    if !matches!(base, Status::New | Status::Rereview) {
        return base;
    }
    // Still needs a review: automation and Claude's progress refine it.
    // The viewer let this head go (見送り); a new push brings it back.
    let skipped_on_head = pr
        .verdict
        .as_ref()
        .is_some_and(|v| v.state == VerdictState::Skipped && v.is_for(&pr.detail.head_sha));
    if skipped_on_head {
        return Status::Skipped;
    }
    let verdict_on_head = pr
        .verdict
        .as_ref()
        .is_some_and(|v| v.state == VerdictState::Done && v.is_for(&pr.detail.head_sha));
    // Under an automatic policy a finished summary with no review on this
    // head is one automation will not send: it was only asked for a summary,
    // or sending failed. With a review on it, GitHub is just catching up.
    let unsent = verdict_on_head
        && my_review(pr, login).and_then(|r| r.commit.as_deref()) != Some(&*pr.detail.head_sha);
    match pr.policy {
        // comment_only leaves the approval to the viewer once Claude is done.
        Some(Policy::CommentOnly) if verdict_on_head => return Status::Decide,
        Some(p) if p.is_auto() && unsent => return Status::Decide,
        Some(p) if p.is_auto() => return Status::Auto,
        _ => {}
    }
    match &pr.verdict {
        Some(v) if v.state == VerdictState::Reviewing => Status::Reviewing,
        _ if verdict_on_head => Status::Decide,
        _ => base,
    }
}

fn my_review<'a>(pr: &'a PullRequest, login: &str) -> Option<&'a crate::github::Review> {
    pr.detail
        .reviews
        .iter()
        .find(|r| is(login, &r.author) && r.state != "PENDING" && r.state != "DISMISSED")
}

fn classify_review_base(pr: &PullRequest, login: &str) -> Status {
    let d = &pr.detail;
    let Some(review) = my_review(pr, login) else {
        return Status::New;
    };
    // Submitting a review clears the request, so a request that exists now
    // was made again after the viewer's review.
    if pr.review_requested {
        return Status::Rereview;
    }
    let pushed_since = review
        .commit
        .as_deref()
        .is_some_and(|c| !d.head_sha.is_empty() && c != d.head_sha);
    if pushed_since {
        return Status::Rereview;
    }
    if review.state == "APPROVED" {
        Status::Approved
    } else {
        Status::WaitingAuthor
    }
}

fn classify_mine(pr: &PullRequest, login: &str) -> Status {
    let d = &pr.detail;
    if d.is_draft {
        return Status::Draft;
    }
    let changes_requested_on_head = d.reviews.iter().any(|r| {
        !is(login, &r.author)
            && r.state == "CHANGES_REQUESTED"
            && r.commit.as_deref().is_none_or(|c| c == d.head_sha)
    });
    let open_thread_from_others = d
        .threads
        .iter()
        .any(|t| !t.resolved && t.last_author.as_deref().is_some_and(|a| !is(login, a)));
    if changes_requested_on_head || open_thread_from_others {
        return Status::Action;
    }
    if matches!(d.ci.as_deref(), Some("FAILURE") | Some("ERROR")) {
        return Status::CiFailed;
    }
    if d.mergeable == "CONFLICTING" {
        return Status::Conflict;
    }
    let approved = match d.review_decision.as_deref() {
        Some("APPROVED") => true,
        // No required reviews on the base: count any approval.
        None => d
            .reviews
            .iter()
            .any(|r| !is(login, &r.author) && r.state == "APPROVED"),
        _ => false,
    };
    let ci_ok = matches!(d.ci.as_deref(), None | Some("SUCCESS"));
    if approved && ci_ok {
        Status::Ready
    } else {
        Status::WaitingReview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::{AuthorInfo, PrDetail, Review, Thread};
    use crate::verdict::Verdict;

    const ME: &str = "me";

    fn review(author: &str, state: &str, commit: &str) -> Review {
        Review {
            author: author.into(),
            state: state.into(),
            submitted_at: None,
            commit: Some(commit.into()),
        }
    }

    fn pr(kind: PrKind, detail: PrDetail) -> PullRequest {
        PullRequest {
            kind,
            author: AuthorInfo {
                login: if kind == PrKind::Mine { ME } else { "alice" }.into(),
            },
            detail: PrDetail {
                head_sha: if detail.head_sha.is_empty() {
                    "head".into()
                } else {
                    detail.head_sha.clone()
                },
                mergeable: if detail.mergeable.is_empty() {
                    "MERGEABLE".into()
                } else {
                    detail.mergeable.clone()
                },
                ..detail
            },
            ..PullRequest::default()
        }
    }

    fn rv(requested: bool, reviews: Vec<Review>) -> PullRequest {
        let mut p = pr(
            PrKind::Review,
            PrDetail {
                reviews,
                ..Default::default()
            },
        );
        p.review_requested = requested;
        p
    }

    fn mine(detail: PrDetail) -> Option<Status> {
        classify(&pr(PrKind::Mine, detail), ME)
    }

    #[test]
    fn review_new_without_my_review() {
        let p = rv(true, vec![review("bob", "APPROVED", "head")]);
        assert_eq!(classify(&p, ME), Some(Status::New));
    }

    #[test]
    fn review_rerequested_after_my_review() {
        let p = rv(true, vec![review("me", "COMMENTED", "head")]);
        assert_eq!(classify(&p, ME), Some(Status::Rereview));
    }

    #[test]
    fn review_pushed_after_my_review() {
        let p = rv(false, vec![review("me", "CHANGES_REQUESTED", "old")]);
        assert_eq!(classify(&p, ME), Some(Status::Rereview));
    }

    #[test]
    fn review_waiting_author_until_push() {
        let p = rv(false, vec![review("Me", "CHANGES_REQUESTED", "head")]);
        assert_eq!(classify(&p, ME), Some(Status::WaitingAuthor));
    }

    #[test]
    fn review_approved_on_head() {
        let p = rv(false, vec![review("me", "APPROVED", "head")]);
        assert_eq!(classify(&p, ME), Some(Status::Approved));
    }

    #[test]
    fn review_dismissed_counts_as_not_reviewed() {
        let p = rv(true, vec![review("me", "DISMISSED", "head")]);
        assert_eq!(classify(&p, ME), Some(Status::New));
    }

    #[test]
    fn assignee_has_no_status() {
        let p = pr(PrKind::Assignee, PrDetail::default());
        assert_eq!(classify(&p, ME), None);
    }

    #[test]
    fn mine_draft_wins() {
        let d = PrDetail {
            is_draft: true,
            ci: Some("FAILURE".into()),
            ..Default::default()
        };
        assert_eq!(mine(d), Some(Status::Draft));
    }

    #[test]
    fn mine_changes_requested_on_head_is_action() {
        let d = PrDetail {
            reviews: vec![review("bob", "CHANGES_REQUESTED", "head")],
            ..Default::default()
        };
        assert_eq!(mine(d), Some(Status::Action));
    }

    #[test]
    fn mine_changes_requested_then_pushed_waits_for_review() {
        let d = PrDetail {
            reviews: vec![review("bob", "CHANGES_REQUESTED", "old")],
            review_decision: Some("CHANGES_REQUESTED".into()),
            ..Default::default()
        };
        assert_eq!(mine(d), Some(Status::WaitingReview));
    }

    #[test]
    fn mine_unresolved_thread_from_others_is_action() {
        let thread = |author: &str| Thread {
            resolved: false,
            last_author: Some(author.into()),
        };
        let d = PrDetail {
            threads: vec![thread("bob")],
            ..Default::default()
        };
        assert_eq!(mine(d), Some(Status::Action));
        let d = PrDetail {
            threads: vec![thread("me")],
            ..Default::default()
        };
        assert_eq!(mine(d), Some(Status::WaitingReview), "I answered last");
    }

    #[test]
    fn mine_ci_failed_then_conflict() {
        let d = PrDetail {
            ci: Some("ERROR".into()),
            mergeable: "CONFLICTING".into(),
            ..Default::default()
        };
        assert_eq!(mine(d), Some(Status::CiFailed));
        let d = PrDetail {
            mergeable: "CONFLICTING".into(),
            ..Default::default()
        };
        assert_eq!(mine(d), Some(Status::Conflict));
    }

    #[test]
    fn mine_ready_needs_approval_and_green_ci() {
        let approved = |ci: Option<&str>| PrDetail {
            review_decision: Some("APPROVED".into()),
            ci: ci.map(Into::into),
            ..Default::default()
        };
        assert_eq!(mine(approved(Some("SUCCESS"))), Some(Status::Ready));
        assert_eq!(mine(approved(None)), Some(Status::Ready), "no checks");
        assert_eq!(mine(approved(Some("PENDING"))), Some(Status::WaitingReview));
    }

    #[test]
    fn mine_without_required_reviews_counts_any_approval() {
        let d = PrDetail {
            review_decision: None,
            reviews: vec![review("bob", "APPROVED", "head")],
            ..Default::default()
        };
        assert_eq!(mine(d), Some(Status::Ready));
        assert_eq!(mine(PrDetail::default()), Some(Status::WaitingReview));
    }

    fn with(mut p: PullRequest, policy: Policy, verdict: Option<Verdict>) -> PullRequest {
        p.policy = Some(policy);
        p.verdict = verdict;
        p
    }

    fn verdict(state: VerdictState, sha: &str) -> Option<Verdict> {
        Some(Verdict {
            state,
            reviewed_sha: sha.into(),
            ..Verdict::default()
        })
    }

    #[test]
    fn auto_policy_turns_pending_review_into_auto() {
        let p = with(rv(true, vec![]), Policy::CommentThenApprove, None);
        assert_eq!(classify(&p, ME), Some(Status::Auto));
        let p = with(
            rv(false, vec![review("me", "COMMENTED", "old")]),
            Policy::ApproveAlways,
            None,
        );
        assert_eq!(
            classify(&p, ME),
            Some(Status::Auto),
            "pushed since: auto re-review"
        );
        let p = with(
            rv(false, vec![review("me", "CHANGES_REQUESTED", "head")]),
            Policy::CommentThenApprove,
            None,
        );
        assert_eq!(
            classify(&p, ME),
            Some(Status::WaitingAuthor),
            "must found: wait for the author"
        );
    }

    #[test]
    fn verdict_for_head_needs_a_decision() {
        let p = with(
            rv(true, vec![]),
            Policy::Ask,
            verdict(VerdictState::Done, "head"),
        );
        assert_eq!(classify(&p, ME), Some(Status::Decide));
        let p = with(
            rv(true, vec![]),
            Policy::Ask,
            verdict(VerdictState::Done, "old"),
        );
        assert_eq!(classify(&p, ME), Some(Status::New), "stale verdict");
        let p = with(
            rv(true, vec![]),
            Policy::Ask,
            verdict(VerdictState::Reviewing, "head"),
        );
        assert_eq!(classify(&p, ME), Some(Status::Reviewing));
    }

    #[test]
    fn comment_only_hands_the_approval_back_once_reviewed() {
        let p = with(rv(true, vec![]), Policy::CommentOnly, None);
        assert_eq!(classify(&p, ME), Some(Status::Auto));
        let p = with(
            rv(true, vec![]),
            Policy::CommentOnly,
            verdict(VerdictState::Done, "head"),
        );
        assert_eq!(classify(&p, ME), Some(Status::Decide));
        let p = with(
            rv(true, vec![]),
            Policy::CommentThenApprove,
            verdict(VerdictState::Done, "head"),
        );
        assert_eq!(classify(&p, ME), Some(Status::Decide), "summary only");
        let p = with(
            rv(true, vec![review("me", "COMMENTED", "old")]),
            Policy::CommentThenApprove,
            verdict(VerdictState::Done, "head"),
        );
        assert_eq!(classify(&p, ME), Some(Status::Decide), "nothing sent yet");
        let p = with(
            rv(true, vec![review("me", "APPROVED", "head")]),
            Policy::CommentThenApprove,
            verdict(VerdictState::Done, "head"),
        );
        assert_eq!(
            classify(&p, ME),
            Some(Status::Auto),
            "sent; the request has not cleared yet"
        );
    }

    #[test]
    fn skipped_head_leaves_today_until_the_next_push() {
        for policy in [Policy::Ask, Policy::CommentOnly] {
            let p = with(
                rv(true, vec![]),
                policy,
                verdict(VerdictState::Skipped, "head"),
            );
            assert_eq!(classify(&p, ME), Some(Status::Skipped), "{policy:?}");
        }
        assert!(!Status::Skipped.needs_me());
        let p = with(
            rv(true, vec![]),
            Policy::Ask,
            verdict(VerdictState::Skipped, "old"),
        );
        assert_eq!(classify(&p, ME), Some(Status::New));
    }

    #[test]
    fn verdict_does_not_override_finished_reviews() {
        let p = with(
            rv(false, vec![review("me", "APPROVED", "head")]),
            Policy::Ask,
            verdict(VerdictState::Done, "head"),
        );
        assert_eq!(classify(&p, ME), Some(Status::Approved));
    }

    #[test]
    fn ids_round_trip() {
        for s in ALL {
            assert_eq!(Status::from_id(s.id()), Some(s));
        }
    }
}
