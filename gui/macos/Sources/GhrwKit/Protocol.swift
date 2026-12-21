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

public struct Verdict: Codable, Hashable {
    /// `reviewing` or `done`.
    public var state: String
    public var reviewedSha: String
    public var must: UInt32
    public var want: UInt32
    public var nit: UInt32
    public var recommend: String?
    public var report: String?

    enum CodingKeys: String, CodingKey {
        case state
        case reviewedSha = "reviewed_sha"
        case must, want, nit, recommend, report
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

    public var id: String { "\(repo)#\(number)" }

    public init(
        repo: String, number: UInt64, title: String = "", author: String = "",
        url: String = "", updatedAt: String = "", labels: [String] = [],
        kind: String = "review", status: String? = nil, statusLabel: String? = nil,
        needsMe: Bool = false, reviewRequested: Bool = false, assigned: Bool = false,
        headSha: String = "", policy: String? = nil, policyLabel: String? = nil,
        rule: RuleRef? = nil, verdict: Verdict? = nil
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
        case rule, verdict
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

    public init(prs: [Pr] = [], warnings: [String] = [], autoActions: [AutoAction] = [],
                polledAt: String = "", actions: [String] = [], hasOnSelect: Bool = false) {
        self.prs = prs
        self.warnings = warnings
        self.autoActions = autoActions
        self.polledAt = polledAt
        self.actions = actions
        self.hasOnSelect = hasOnSelect
    }

    enum CodingKeys: String, CodingKey {
        case prs, warnings
        case autoActions = "auto_actions"
        case polledAt = "polled_at"
        case actions
        case hasOnSelect = "has_on_select"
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

    enum CodingKeys: String, CodingKey {
        case type, repo, number, action, target, policy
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
