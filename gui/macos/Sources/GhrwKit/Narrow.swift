import Foundation

/// What the list is narrowed to, on top of the tab and the time filter.
public struct Narrow: Equatable {
    /// Words that must all appear in the PR's number, author, repository,
    /// title, labels or status.
    public var text: String
    public var author: String?
    /// `owner/repo`.
    public var repo: String?

    public init(text: String = "", author: String? = nil, repo: String? = nil) {
        self.text = text
        self.author = author
        self.repo = repo
    }

    public var isEmpty: Bool { words.isEmpty && author == nil && repo == nil }

    private var words: [String] { text.split(whereSeparator: \.isWhitespace).map(String.init) }

    public func matches(_ pr: Pr) -> Bool {
        matches(repo: pr.repo, number: pr.number, author: pr.author,
                texts: [pr.title, pr.statusLabel ?? ""] + pr.labels)
    }

    /// `author` and `title` are the PR's, which the history does not have;
    /// nil when the PR is no longer listed.
    public func matches(_ a: AutoAction, pr: Pr?) -> Bool {
        matches(repo: a.repo, number: a.number, author: pr?.author,
                texts: [a.action, a.rule, a.note, pr?.title ?? ""])
    }

    private func matches(repo: String, number: UInt64, author: String?, texts: [String]) -> Bool {
        if let want = self.repo, want != repo { return false }
        if let want = self.author, author?.caseInsensitiveCompare(want) != .orderedSame { return false }
        return words.allSatisfy { word in
            // `#123` is a number and nothing else.
            if word.hasPrefix("#") { return "#\(number)".hasPrefix(word) }
            if String(number).hasPrefix(word) { return true }
            return ([repo, author ?? ""] + texts).contains { $0.localizedCaseInsensitiveContains(word) }
        }
    }
}

/// An author or repository to narrow to, with how many rows it has.
public struct NarrowChoice: Equatable, Identifiable {
    public var name: String
    public var count: Int
    public var id: String { name }

    /// Most rows first, then by name.
    static func from(_ names: [String]) -> [NarrowChoice] {
        Dictionary(grouping: names, by: { $0 })
            .map { NarrowChoice(name: $0.key, count: $0.value.count) }
            .sorted { $0.count != $1.count ? $0.count > $1.count : $0.name < $1.name }
    }
}

extension Pr {
    /// `repo` without its owner.
    public var repoName: String { repo.split(separator: "/").last.map(String.init) ?? repo }
}

extension Snapshot {
    /// The auto tab's history.
    public func autoRows(narrow: Narrow = Narrow()) -> [AutoAction] {
        guard !narrow.isEmpty else { return autoActions }
        let byID = Dictionary(prs.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        return autoActions.filter { narrow.matches($0, pr: byID["\($0.repo)#\($0.number)"]) }
    }

    /// Authors in the tab, for a menu. The current author is not applied, so
    /// the menu can switch to another one.
    public func authors(in tab: Tab, filter: TimeFilter = .all, summaryOnly: Bool = false,
                        narrow: Narrow = Narrow(), now: Date = Date()) -> [NarrowChoice] {
        var n = narrow
        n.author = nil
        if tab == .auto {
            let byID = Dictionary(prs.map { ($0.id, $0.author) }, uniquingKeysWith: { a, _ in a })
            return NarrowChoice.from(autoRows(narrow: n).compactMap { byID["\($0.repo)#\($0.number)"] })
        }
        return NarrowChoice.from(rows(in: tab, filter: filter, summaryOnly: summaryOnly, narrow: n, now: now)
            .map(\.author))
    }

    /// Repositories in the tab, likewise.
    public func repos(in tab: Tab, filter: TimeFilter = .all, summaryOnly: Bool = false,
                      narrow: Narrow = Narrow(), now: Date = Date()) -> [NarrowChoice] {
        var n = narrow
        n.repo = nil
        if tab == .auto { return NarrowChoice.from(autoRows(narrow: n).map(\.repo)) }
        return NarrowChoice.from(rows(in: tab, filter: filter, summaryOnly: summaryOnly, narrow: n, now: now)
            .map(\.repo))
    }
}
