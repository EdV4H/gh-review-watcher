import Foundation

/// The tabs, the same as the TUI's.
public enum Tab: String, CaseIterable, Identifiable {
    case today, review, mine, auto

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .today: return "今やること"
        case .review: return "レビュー依頼"
        case .mine: return "自分の PR"
        case .auto: return "自動"
        }
    }

    public func contains(_ pr: Pr) -> Bool {
        switch self {
        case .today: return pr.needsMe
        case .review: return pr.kind != "mine"
        case .mine: return pr.kind == "mine"
        case .auto: return false
        }
    }
}

/// Only PRs updated recently, like the TUI's Tab key.
public enum TimeFilter: String, CaseIterable, Identifiable {
    case all, day, week

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .all: return "全部"
        case .day: return "24h"
        case .week: return "7d"
        }
    }

    public var next: TimeFilter {
        switch self {
        case .all: return .day
        case .day: return .week
        case .week: return .all
        }
    }

    /// PRs whose time cannot be read are kept, like the TUI.
    public func contains(_ pr: Pr, now: Date = Date()) -> Bool {
        let hours: Double
        switch self {
        case .all: return true
        case .day: hours = 24
        case .week: hours = 24 * 7
        }
        guard let t = parseTime(pr.updatedAt) else { return true }
        return now.timeIntervalSince(t) < hours * 3600
    }
}

/// Status ids in the order the TUI sorts them (`Status::ALL` in ghrw-core).
public let statusOrder = [
    "new", "rereview", "decide", "reviewing", "auto", "waiting_author", "approved",
    "skipped", "action", "ci_failed", "conflict", "ready", "waiting_review", "draft",
]

public struct RulePolicy: Identifiable, Hashable {
    public let id: String
    public let label: String
}

/// Policies offered when adding a rule, in the TUI's order.
public let rulePolicies = [
    RulePolicy(id: "comment_then_approve", label: "自動（指摘が無ければ Approve）"),
    RulePolicy(id: "comment_only", label: "コメントのみ"),
    RulePolicy(id: "approve_always", label: "常に Approve"),
    RulePolicy(id: "ask", label: "確認（自動にしない）"),
]

/// Days until a rule added from a client should be looked at again.
public let ruleReviewDays = 30

extension Snapshot {
    /// The rows of a tab: ones that need the viewer first, then by status,
    /// then most recently updated. Same order as the TUI.
    public func rows(in tab: Tab, filter: TimeFilter = .all, summaryOnly: Bool = false,
                     narrow: Narrow = Narrow(), now: Date = Date()) -> [Pr] {
        prs.filter { passes($0, tab, filter, summaryOnly, now) && narrow.matches($0) }.sorted { a, b in
            if a.needsMe != b.needsMe { return a.needsMe }
            let ra = a.status.flatMap { statusOrder.firstIndex(of: $0) } ?? Int.max
            let rb = b.status.flatMap { statusOrder.firstIndex(of: $0) } ?? Int.max
            if ra != rb { return ra < rb }
            return a.updatedAt > b.updatedAt
        }
    }

    /// The auto tab is a history and is not filtered by time, like the TUI.
    public func count(in tab: Tab, filter: TimeFilter = .all, summaryOnly: Bool = false,
                      narrow: Narrow = Narrow(), now: Date = Date()) -> Int {
        tab == .auto
            ? autoRows(narrow: narrow).count
            : prs.filter { passes($0, tab, filter, summaryOnly, now) && narrow.matches($0) }.count
    }

    /// `summaryOnly` keeps PRs Claude has written a summary for (the TUI's `s`).
    private func passes(_ pr: Pr, _ tab: Tab, _ filter: TimeFilter, _ summaryOnly: Bool, _ now: Date) -> Bool {
        tab.contains(pr) && filter.contains(pr, now: now) && (!summaryOnly || pr.verdict?.hasSummary == true)
    }
}

/// `$XDG_STATE_HOME/gh-review-watcher/daemon.sock`, else
/// `~/.local/state/gh-review-watcher/daemon.sock`, like the daemon.
public func daemonSocketPath(environment: [String: String] = ProcessInfo.processInfo.environment,
                             home: String = NSHomeDirectory()) -> String {
    let base: String
    if let xdg = environment["XDG_STATE_HOME"], !xdg.isEmpty {
        base = xdg
    } else {
        base = (home as NSString).appendingPathComponent(".local/state")
    }
    return (base as NSString).appendingPathComponent("gh-review-watcher/daemon.sock")
}

/// Parses RFC 3339 times from GitHub (`...Z`) and chrono (`.123456789+00:00`).
/// Fractional seconds are dropped.
public func parseTime(_ s: String) -> Date? {
    var text = s
    if let dot = text.firstIndex(of: "."), let end = text[dot...].firstIndex(where: { !$0.isNumber && $0 != "." }) {
        text.removeSubrange(dot..<end)
    }
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime]
    return f.date(from: text)
}

/// A notification to show for an event, or nil for ones not worth a banner.
public struct Notice: Equatable {
    public var title: String
    public var body: String
    public var url: String?
}

public func notice(for event: Event) -> Notice? {
    switch event {
    case .newPr(let pr):
        return Notice(title: "レビュー依頼: \(pr.repo)#\(pr.number)",
                      body: "\(pr.title)（\(pr.author)）", url: pr.url)
    case let .statusChanged(pr, _, _) where pr.needsMe:
        let label = pr.statusLabel ?? pr.status ?? ""
        let side = pr.kind == "mine" ? "自分の PR" : "レビュー"
        return Notice(title: "\(label): \(pr.repo)#\(pr.number)",
                      body: "\(side) · \(pr.title)", url: pr.url)
    case .autoAction(let a):
        return Notice(title: "自動で \(a.action): \(a.repo)#\(a.number)",
                      body: a.note.isEmpty ? "方針 \(a.policy)（\(a.rule)）" : a.note,
                      url: a.url?.absoluteString)
    case .statusChanged, .removed, .unknown:
        return nil
    }
}

/// `YYYY-MM-DD` `days` after `date`, in the local calendar.
public func reviewByDate(from date: Date = Date(), days: Int = ruleReviewDays) -> String {
    let cal = Calendar(identifier: .gregorian)
    let d = cal.date(byAdding: .day, value: days, to: date) ?? date
    let c = cal.dateComponents([.year, .month, .day], from: d)
    return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
}
