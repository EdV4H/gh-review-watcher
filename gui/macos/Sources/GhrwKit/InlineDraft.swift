import Foundation

public extension Finding {
    /// Shields badge, like the summary comment (`review-body.jq`).
    var badge: String {
        let color: String
        switch severity {
        case "must": color = "red"
        case "want": color = "orange"
        default: color = "lightgrey"
        }
        return "![\(severity)](https://img.shields.io/badge/review-\(severity)-\(color).svg)"
    }

    /// The text an inline comment starts from; the viewer can edit it.
    var inlineBody: String {
        var parts = ["\(badge) **\(title)**"]
        if !problem.isEmpty { parts.append("- **問題**: \(problem)") }
        if !impact.isEmpty { parts.append("- **影響**: \(impact)") }
        if !suggestion.isEmpty { parts.append("- **提案**: \(suggestion)") }
        return parts.joined(separator: "\n")
    }
}

public struct ReviewEvent: Identifiable, Hashable, Sendable {
    /// `COMMENT`, `REQUEST_CHANGES` or `APPROVE`.
    public let id: String
    public let label: String
}

/// What the viewer is putting together on the inline screen: which findings
/// to send, their (edited) text, the review body and the event.
public struct InlineDraft: Equatable {
    public static let events = [
        ReviewEvent(id: "COMMENT", label: "コメント"),
        ReviewEvent(id: "REQUEST_CHANGES", label: "変更依頼"),
        ReviewEvent(id: "APPROVE", label: "Approve"),
    ]

    /// The verdict's `reviewed_sha`; the comments' lines are in it.
    public let sha: String
    public var picked: [Bool]
    public var bodies: [String]
    public var body: String
    public var event: String

    /// must and want start picked, nit does not. The event follows the
    /// verdict: changes requested when there is a must.
    public init(verdict: Verdict) {
        sha = verdict.reviewedSha
        picked = verdict.findings.map { $0.severity != "nit" }
        bodies = verdict.findings.map(\.inlineBody)
        body = verdict.summary ?? ""
        event = verdict.must > 0 ? "REQUEST_CHANGES" : "COMMENT"
    }

    public var pickedCount: Int { picked.filter { $0 }.count }

    /// Something the daemon will take: a comment, a body or an approval.
    public func canSend(findings: [Finding]) -> Bool {
        let comments = review(findings: findings).comments
        if comments.contains(where: { $0.body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) {
            return false
        }
        return !comments.isEmpty || event == "APPROVE"
            || !body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    public func review(findings: [Finding]) -> ReviewDraft {
        let comments = findings.indices.compactMap { i -> InlineComment? in
            guard picked.indices.contains(i), picked[i], bodies.indices.contains(i) else { return nil }
            let f = findings[i]
            guard !f.path.isEmpty, f.lineStart > 0 else { return nil }
            return InlineComment(path: f.path, lineStart: f.lineStart, lineEnd: f.lineEnd, body: bodies[i])
        }
        return ReviewDraft(sha: sha, event: event, body: body, comments: comments)
    }
}
