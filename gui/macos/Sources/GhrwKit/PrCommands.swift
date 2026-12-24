/// One thing the summary screen can do with a PR.
public enum PrCommand: Hashable {
    /// Run one of the `[[actions]]`.
    case action(String)
    /// Open the screen that sends findings as inline comments.
    case inline

    public var title: String {
        switch self {
        case .action(let name): return name
        case .inline: return "指摘を選んでインラインコメントで送る…"
        }
    }
}

/// What the summary screen's single button does when pressed, and what its
/// menu holds.
public struct PrCommands: Equatable {
    public var primary: PrCommand
    /// `primary` is what the verdict recommends.
    public var isRecommended: Bool
    public var others: [PrCommand]

    /// Nil when there is nothing to do with the PR.
    public init?(actions: [String], recommended: String?, canInline: Bool) {
        var all = actions.map(PrCommand.action)
        if canInline { all.append(.inline) }
        let pick = recommended.map(PrCommand.action).flatMap { all.contains($0) ? $0 : nil }
        guard let primary = pick ?? all.first else { return nil }
        self.primary = primary
        isRecommended = pick != nil
        others = all.filter { $0 != primary }
    }
}
