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
    /// The obvious next step: what the verdict recommends, or making a
    /// summary when there is none. Nil when nothing stands out; the button
    /// then only opens the menu, so a stray click runs nothing.
    public var primary: PrCommand?
    /// `primary` is what the verdict recommends.
    public var isRecommended: Bool
    public var others: [PrCommand]

    /// Nil when there is nothing to do with the PR.
    public init?(_ pr: Pr, canInline: Bool) {
        var all = pr.actions.map(PrCommand.action)
        if canInline { all.append(.inline) }
        guard !all.isEmpty else { return nil }
        func usable(_ name: String?) -> PrCommand? {
            name.map(PrCommand.action).flatMap { all.contains($0) ? $0 : nil }
        }
        let recommended = usable(pr.recommendedAction)
        let primary = recommended ?? usable(pr.neededSummaryAction)
        self.primary = primary
        isRecommended = recommended != nil
        others = all.filter { $0 != primary }
    }
}
