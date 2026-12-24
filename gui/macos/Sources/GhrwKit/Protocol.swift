import Foundation

/// Mirrors `crates/ghrw-proto`. The daemon sends one JSON object per line.
/// `crates/ghrw-proto/fixtures/*.jsonl` are written by the Rust tests and read
/// by `ProtocolTests`, so a change on one side fails the other's tests.
public let protocolVersion: UInt32 = 1

public struct RuleRef: Codable, Hashable {
    public var id: String
    public var guard_: Bool
    /// Past its `review_by`.
    public var expired: Bool

    public init(id: String, guard_: Bool = false, expired: Bool = false) {
        self.id = id
        self.guard_ = guard_
        self.expired = expired
    }

    enum CodingKeys: String, CodingKey {
        case id
        case guard_ = "guard"
        case expired
    }
}

/// One review finding; lines are in the PR's head at `reviewed_sha`.
public struct Finding: Codable, Hashable {
    /// `must`, `want` or `nit`.
    public var severity: String
    public var title: String
    public var path: String
    public var lineStart: UInt32
    public var lineEnd: UInt32?
    public var problem: String
    public var impact: String
    public var suggestion: String

    public init(severity: String, title: String = "", path: String = "",
                lineStart: UInt32 = 0, lineEnd: UInt32? = nil, problem: String = "",
                impact: String = "", suggestion: String = "") {
        self.severity = severity
        self.title = title
        self.path = path
        self.lineStart = lineStart
        self.lineEnd = lineEnd
        self.problem = problem
        self.impact = impact
        self.suggestion = suggestion
    }

    enum CodingKeys: String, CodingKey {
        case severity, title, path
        case lineStart = "line_start"
        case lineEnd = "line_end"
        case problem, impact, suggestion
    }

    /// `path#L10-L12` at `sha` in `repo`, for the browser.
    public func permalink(repo: String, sha: String) -> URL? {
        guard !path.isEmpty, !sha.isEmpty else { return nil }
        var s = "https://github.com/\(repo)/blob/\(sha)/\(path)"
        if lineStart > 0 {
            s += "#L\(lineStart)"
            if let end = lineEnd, end > lineStart { s += "-L\(end)" }
        }
        return URL(string: s)
    }

    /// `src/a.rs:10-12`.
    public var location: String {
        guard lineStart > 0 else { return path }
        if let end = lineEnd, end > lineStart { return "\(path):\(lineStart)-\(end)" }
        return "\(path):\(lineStart)"
    }
}

public struct Verdict: Codable, Hashable {
    /// `reviewing`, `done` or `skipped`.
    public var state: String
    public var reviewedSha: String
    public var must: UInt32
    public var want: UInt32
    public var nit: UInt32
    public var recommend: String?
    public var report: String?
    /// Overview of the review, one or two sentences.
    public var summary: String?
    /// must, then want, then nit.
    public var findings: [Finding]

    public init(state: String, reviewedSha: String = "", must: UInt32 = 0, want: UInt32 = 0,
                nit: UInt32 = 0, recommend: String? = nil, report: String? = nil,
                summary: String? = nil, findings: [Finding] = []) {
        self.state = state
        self.reviewedSha = reviewedSha
        self.must = must
        self.want = want
        self.nit = nit
        self.recommend = recommend
        self.report = report
        self.summary = summary
        self.findings = findings
    }

    enum CodingKeys: String, CodingKey {
        case state
        case reviewedSha = "reviewed_sha"
        case must, want, nit, recommend, report, summary, findings
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        state = try c.decode(String.self, forKey: .state)
        reviewedSha = try c.decode(String.self, forKey: .reviewedSha)
        must = try c.decode(UInt32.self, forKey: .must)
        want = try c.decode(UInt32.self, forKey: .want)
        nit = try c.decode(UInt32.self, forKey: .nit)
        recommend = try c.decodeIfPresent(String.self, forKey: .recommend)
        report = try c.decodeIfPresent(String.self, forKey: .report)
        // Older daemons do not send these.
        summary = try c.decodeIfPresent(String.self, forKey: .summary)
        findings = try c.decodeIfPresent([Finding].self, forKey: .findings) ?? []
    }

    /// How the summary's alert reads, like the posted comment's
    /// `[!CAUTION]` / `[!WARNING]` / `[!NOTE]`.
    public enum Tone: Equatable { case caution, warning, note }

    public var tone: Tone {
        if must > 0 { return .caution }
        if want > 0 { return .warning }
        return .note
    }

    /// Claude finished a review (done, or done and then skipped), so there
    /// is a summary to read. Like `Verdict::has_summary` in ghrw-core.
    public var hasSummary: Bool {
        state == "done" || state == "skipped"
    }
}

/// The description and the size of the change, straight from GitHub.
public struct About: Codable, Hashable {
    /// Markdown. The daemon cuts very long ones.
    public var body: String
    /// Branch names.
    public var base: String
    public var head: String
    public var additions: UInt32
    public var deletions: UInt32
    public var changedFiles: UInt32
    /// Paths of the first 100 changed files.
    public var files: [String]

    public init(body: String = "", base: String = "", head: String = "", additions: UInt32 = 0,
                deletions: UInt32 = 0, changedFiles: UInt32 = 0, files: [String] = []) {
        self.body = body
        self.base = base
        self.head = head
        self.additions = additions
        self.deletions = deletions
        self.changedFiles = changedFiles
        self.files = files
    }

    enum CodingKeys: String, CodingKey {
        case body, base, head, additions, deletions
        case changedFiles = "changed_files"
        case files
    }
}

public struct Pr: Codable, Hashable, Identifiable {
    public var repo: String
    public var number: UInt64
    public var title: String
    public var author: String
    public var url: String
    public var updatedAt: String
    public var labels: [String]
    /// `review`, `mine` or `assigned`.
    public var kind: String
    /// Status id (`new`, `decide`, `ci_failed`, ...); nil for assigned-only.
    public var status: String?
    public var statusLabel: String?
    /// The ball is in the viewer's court.
    public var needsMe: Bool
    public var reviewRequested: Bool
    public var assigned: Bool
    public var headSha: String
    public var policy: String?
    public var policyLabel: String?
    public var rule: RuleRef?
    public var verdict: Verdict?
    /// Names of the `[[actions]]` whose `when` matches this PR.
    public var actions: [String]
    /// The one of `actions` the verdict recommends, to highlight.
    public var recommendedAction: String?
    /// The one of `actions` that makes the summary.
    public var summaryAction: String?
    /// Merge method (`MERGE`, `SQUASH`, `REBASE`) when GitHub's auto-merge is on.
    public var autoMerge: String?
    /// `[[actions]]` (or `Pr.submitReview`) the daemon is running on this PR.
    public var running: [String]
    /// Nil until the daemon fetched the PR, or from an older daemon.
    public var about: About?

    /// What `running` holds while `[submit_review]` sends a review.
    public static let submitReview = "[submit_review]"

    public var isRunning: Bool { !running.isEmpty }

    public var id: String { "\(repo)#\(number)" }

    /// The summary was made for an older head (the author pushed since).
    public var summaryIsStale: Bool {
        guard let v = verdict, !v.reviewedSha.isEmpty, !headSha.isEmpty else { return false }
        return v.reviewedSha != headSha
    }

    /// What to press to get a summary, when there is none for the head.
    public var neededSummaryAction: String? {
        if let v = verdict, v.state == "reviewing" || !summaryIsStale { return nil }
        return summaryAction
    }

    public init(
        repo: String, number: UInt64, title: String = "", author: String = "",
        url: String = "", updatedAt: String = "", labels: [String] = [],
        kind: String = "review", status: String? = nil, statusLabel: String? = nil,
        needsMe: Bool = false, reviewRequested: Bool = false, assigned: Bool = false,
        headSha: String = "", policy: String? = nil, policyLabel: String? = nil,
        rule: RuleRef? = nil, verdict: Verdict? = nil, actions: [String] = [],
        recommendedAction: String? = nil, summaryAction: String? = nil, autoMerge: String? = nil, running: [String] = [],
        about: About? = nil
    ) {
        self.repo = repo
        self.number = number
        self.title = title
        self.author = author
        self.url = url
        self.updatedAt = updatedAt
        self.labels = labels
        self.kind = kind
        self.status = status
        self.statusLabel = statusLabel
        self.needsMe = needsMe
        self.reviewRequested = reviewRequested
        self.assigned = assigned
        self.headSha = headSha
        self.policy = policy
        self.policyLabel = policyLabel
        self.rule = rule
        self.verdict = verdict
        self.actions = actions
        self.recommendedAction = recommendedAction
        self.summaryAction = summaryAction
        self.autoMerge = autoMerge
        self.running = running
        self.about = about
    }

    enum CodingKeys: String, CodingKey {
        case repo, number, title, author, url
        case updatedAt = "updated_at"
        case labels, kind, status
        case statusLabel = "status_label"
        case needsMe = "needs_me"
        case reviewRequested = "review_requested"
        case assigned
        case headSha = "head_sha"
        case policy
        case policyLabel = "policy_label"
        case rule, verdict, actions
        case recommendedAction = "recommended_action"
        case summaryAction = "summary_action"
        case autoMerge = "auto_merge"
        case running, about
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        repo = try c.decode(String.self, forKey: .repo)
        number = try c.decode(UInt64.self, forKey: .number)
        title = try c.decode(String.self, forKey: .title)
        author = try c.decode(String.self, forKey: .author)
        url = try c.decode(String.self, forKey: .url)
        updatedAt = try c.decode(String.self, forKey: .updatedAt)
        labels = try c.decode([String].self, forKey: .labels)
        kind = try c.decode(String.self, forKey: .kind)
        status = try c.decodeIfPresent(String.self, forKey: .status)
        statusLabel = try c.decodeIfPresent(String.self, forKey: .statusLabel)
        needsMe = try c.decode(Bool.self, forKey: .needsMe)
        reviewRequested = try c.decode(Bool.self, forKey: .reviewRequested)
        assigned = try c.decode(Bool.self, forKey: .assigned)
        headSha = try c.decode(String.self, forKey: .headSha)
        policy = try c.decodeIfPresent(String.self, forKey: .policy)
        policyLabel = try c.decodeIfPresent(String.self, forKey: .policyLabel)
        rule = try c.decodeIfPresent(RuleRef.self, forKey: .rule)
        verdict = try c.decodeIfPresent(Verdict.self, forKey: .verdict)
        // Older daemons do not send it.
        actions = try c.decodeIfPresent([String].self, forKey: .actions) ?? []
        recommendedAction = try c.decodeIfPresent(String.self, forKey: .recommendedAction)
        summaryAction = try c.decodeIfPresent(String.self, forKey: .summaryAction)
        autoMerge = try c.decodeIfPresent(String.self, forKey: .autoMerge)
        running = try c.decodeIfPresent([String].self, forKey: .running) ?? []
        about = try c.decodeIfPresent(About.self, forKey: .about)
    }
}

public struct AutoAction: Codable, Hashable, Identifiable {
    public var at: String
    public var repo: String
    public var number: UInt64
    public var action: String
    public var policy: String
    public var rule: String
    public var sha: String
    public var note: String

    public var id: String { "\(at) \(repo)#\(number) \(action)" }
    public var url: URL? { URL(string: "https://github.com/\(repo)/pull/\(number)") }
}

public struct Snapshot: Codable, Equatable {
    public var prs: [Pr]
    public var warnings: [String]
    public var autoActions: [AutoAction]
    /// RFC 3339 time of the poll.
    public var polledAt: String
    /// Names of the configured `[[actions]]`.
    public var actions: [String]
    /// `[on_select]` is configured, so `ClientMsg.select` does something.
    public var hasOnSelect: Bool
    /// `[submit_review]` is configured, so `ClientMsg.submitReview` does something.
    public var hasSubmitReview: Bool
    /// Seconds between polls; 0 from daemons that do not send it.
    public var interval: UInt64

    public init(prs: [Pr] = [], warnings: [String] = [], autoActions: [AutoAction] = [],
                polledAt: String = "", actions: [String] = [], hasOnSelect: Bool = false,
                hasSubmitReview: Bool = false, interval: UInt64 = 0) {
        self.prs = prs
        self.warnings = warnings
        self.autoActions = autoActions
        self.polledAt = polledAt
        self.actions = actions
        self.hasOnSelect = hasOnSelect
        self.hasSubmitReview = hasSubmitReview
        self.interval = interval
    }

    enum CodingKeys: String, CodingKey {
        case prs, warnings
        case autoActions = "auto_actions"
        case polledAt = "polled_at"
        case actions
        case hasOnSelect = "has_on_select"
        case hasSubmitReview = "has_submit_review"
        case interval
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        prs = try c.decode([Pr].self, forKey: .prs)
        warnings = try c.decode([String].self, forKey: .warnings)
        autoActions = try c.decode([AutoAction].self, forKey: .autoActions)
        polledAt = try c.decode(String.self, forKey: .polledAt)
        actions = try c.decode([String].self, forKey: .actions)
        // Older daemons do not send it.
        hasOnSelect = try c.decodeIfPresent(Bool.self, forKey: .hasOnSelect) ?? false
        hasSubmitReview = try c.decodeIfPresent(Bool.self, forKey: .hasSubmitReview) ?? false
        interval = try c.decodeIfPresent(UInt64.self, forKey: .interval) ?? 0
    }
}

/// Something that happened in one poll.
public enum Event: Equatable {
    case newPr(Pr)
    case removed(Pr)
    case statusChanged(pr: Pr, from: String?, to: String?)
    case autoAction(AutoAction)
    /// A kind this client does not know yet (newer daemon).
    case unknown(String)
}

extension Event: Decodable {
    enum CodingKeys: String, CodingKey {
        case kind, pr, from, to, action
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decode(String.self, forKey: .kind)
        switch kind {
        case "new_pr":
            self = .newPr(try c.decode(Pr.self, forKey: .pr))
        case "removed":
            self = .removed(try c.decode(Pr.self, forKey: .pr))
        case "status_changed":
            self = .statusChanged(
                pr: try c.decode(Pr.self, forKey: .pr),
                from: try c.decodeIfPresent(String.self, forKey: .from),
                to: try c.decodeIfPresent(String.self, forKey: .to))
        case "auto_action":
            self = .autoAction(try c.decode(AutoAction.self, forKey: .action))
        default:
            self = .unknown(kind)
        }
    }
}

/// Daemon → client.
public enum ServerMsg: Equatable {
    case hello(version: UInt32, pid: UInt32)
    case snapshot(Snapshot)
    case event(Event)
    /// The last poll failed; the previous snapshot still stands.
    case pollError(String)
    /// Reply to a request.
    case ack(ok: Bool, message: String)
    /// A type this client does not know yet (newer daemon).
    case unknown(String)
}

extension ServerMsg: Decodable {
    enum CodingKeys: String, CodingKey {
        case type, version, pid, event, message, ok
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let type = try c.decode(String.self, forKey: .type)
        switch type {
        case "hello":
            self = .hello(version: try c.decode(UInt32.self, forKey: .version),
                          pid: try c.decode(UInt32.self, forKey: .pid))
        case "snapshot":
            self = .snapshot(try Snapshot(from: decoder))
        case "event":
            self = .event(try c.decode(Event.self, forKey: .event))
        case "poll_error":
            self = .pollError(try c.decode(String.self, forKey: .message))
        case "ack":
            self = .ack(ok: try c.decode(Bool.self, forKey: .ok),
                        message: try c.decode(String.self, forKey: .message))
        default:
            self = .unknown(type)
        }
    }

    /// Decode one line (without or with its trailing newline).
    public static func decode(line: Data) throws -> ServerMsg {
        try JSONDecoder().decode(ServerMsg.self, from: line)
    }
}

/// What a rule added from a client matches on.
public enum RuleTarget: Equatable, Encodable {
    case author(String)
    case repo(String)
    case label(String)

    enum CodingKeys: String, CodingKey { case field, value }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .author(let v):
            try c.encode("author", forKey: .field)
            try c.encode(v, forKey: .value)
        case .repo(let v):
            try c.encode("repo", forKey: .field)
            try c.encode(v, forKey: .value)
        case .label(let v):
            try c.encode("label", forKey: .field)
            try c.encode(v, forKey: .value)
        }
    }
}

/// One inline comment; lines are in the head at the draft's `sha`.
public struct InlineComment: Codable, Hashable {
    public var path: String
    public var lineStart: UInt32
    public var lineEnd: UInt32?
    public var body: String

    public init(path: String, lineStart: UInt32, lineEnd: UInt32? = nil, body: String) {
        self.path = path
        self.lineStart = lineStart
        self.lineEnd = lineEnd
        self.body = body
    }

    enum CodingKeys: String, CodingKey {
        case path
        case lineStart = "line_start"
        case lineEnd = "line_end"
        case body
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(path, forKey: .path)
        try c.encode(lineStart, forKey: .lineStart)
        // Written as null rather than left out, like the Rust side.
        try c.encode(lineEnd, forKey: .lineEnd)
        try c.encode(body, forKey: .body)
    }
}

/// A review put together from a summary's findings (`[submit_review]`).
public struct ReviewDraft: Codable, Hashable {
    /// The commit the comments' lines are in (the verdict's `reviewed_sha`).
    public var sha: String
    /// `COMMENT`, `REQUEST_CHANGES` or `APPROVE`.
    public var event: String
    public var body: String
    public var comments: [InlineComment]

    public init(sha: String, event: String, body: String, comments: [InlineComment]) {
        self.sha = sha
        self.event = event
        self.body = body
        self.comments = comments
    }
}

/// Client → daemon.
public enum ClientMsg: Equatable, Encodable {
    /// Poll now.
    case refresh
    /// Run one of the configured `[[actions]]` (by name) on a PR.
    case runAction(repo: String, number: UInt64, action: String)
    /// Run `[on_select]` on a PR (the TUI's Enter).
    case select(repo: String, number: UInt64)
    /// Append a rule to rules.toml. `reviewBy` is `YYYY-MM-DD`.
    case addRule(target: RuleTarget, policy: String, reviewBy: String?)
    /// Send one review with inline comments through `[submit_review]`.
    case submitReview(repo: String, number: UInt64, review: ReviewDraft)

    enum CodingKeys: String, CodingKey {
        case type, repo, number, action, target, policy, review
        case reviewBy = "review_by"
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .refresh:
            try c.encode("refresh", forKey: .type)
        case let .runAction(repo, number, action):
            try c.encode("run_action", forKey: .type)
            try c.encode(repo, forKey: .repo)
            try c.encode(number, forKey: .number)
            try c.encode(action, forKey: .action)
        case let .select(repo, number):
            try c.encode("select", forKey: .type)
            try c.encode(repo, forKey: .repo)
            try c.encode(number, forKey: .number)
        case let .addRule(target, policy, reviewBy):
            try c.encode("add_rule", forKey: .type)
            try c.encode(target, forKey: .target)
            try c.encode(policy, forKey: .policy)
            // Written as null rather than left out, like the Rust side.
            try c.encode(reviewBy, forKey: .reviewBy)
        case let .submitReview(repo, number, review):
            try c.encode("submit_review", forKey: .type)
            try c.encode(repo, forKey: .repo)
            try c.encode(number, forKey: .number)
            try c.encode(review, forKey: .review)
        }
    }

    /// One line, with the trailing newline.
    public func line() throws -> Data {
        var data = try JSONEncoder().encode(self)
        data.append(0x0A)
        return data
    }
}

/// Splits a byte stream into lines.
public struct LineBuffer {
    private var pending = Data()

    public init() {}

    /// Add bytes; returns the complete lines (without newlines) they finish.
    public mutating func append(_ data: Data) -> [Data] {
        pending.append(data)
        var lines: [Data] = []
        while let i = pending.firstIndex(of: 0x0A) {
            let line = pending[pending.startIndex..<i]
            if !line.isEmpty { lines.append(Data(line)) }
            pending = Data(pending[pending.index(after: i)...])
        }
        return lines
    }
}
