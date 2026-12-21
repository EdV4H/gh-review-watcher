import AppKit
import Foundation
import GhrwKit

/// Holds the daemon connection and the latest snapshot. Reconnects every few
/// seconds while the daemon is not there.
@MainActor
final class BoardModel: ObservableObject {
    enum Link: Equatable {
        case connecting
        case connected(pid: UInt32)
        case down(String)
        case incompatible(UInt32)
    }

    @Published private(set) var snapshot = Snapshot()
    @Published private(set) var link = Link.connecting
    @Published private(set) var pollError: String?
    /// The daemon's reply to the last request, shown in the footer.
    @Published private(set) var notice: String?
    @Published var tab: Tab = .today {
        didSet { selected = 0 }
    }
    @Published var filter: TimeFilter = .all {
        didSet { selected = 0 }
    }
    /// Only PRs with a Claude summary (key `s`, like the TUI).
    @Published var summaryOnly = false {
        didSet { selected = 0 }
    }
    /// Index of the highlighted row in `rows` (keyboard selection).
    @Published var selected = 0
    /// The global shortcut, or why it is not there; shown in the footer.
    @Published var hotkeyHint: String?
    /// A refresh was asked for and its snapshot has not come yet.
    @Published private(set) var refreshing = false
    /// The PR whose summary is open (Space or the まとめ chip), by `Pr.id`.
    @Published private(set) var summaryID: String?
    /// The summary shows the inline screen (pick findings, edit, send).
    @Published var inlineMode = false
    /// Inline drafts by `Pr.id@reviewed_sha`, kept while the app runs so
    /// going back to the list does not lose edits.
    @Published private var drafts: [String: InlineDraft] = [:]

    private var connection: DaemonConnection?
    private var retry: Task<Void, Never>?
    private let notifier = Notifier()
    let socketPath = daemonSocketPath()

    init() {
        notifier.requestPermission()
        connect()
    }

    /// For the menu bar: not narrowed by the time filter.
    var needsMeCount: Int { snapshot.count(in: .today) }

    /// The rows of the current tab under the time filter.
    var rows: [Pr] { snapshot.rows(in: tab, filter: filter, summaryOnly: summaryOnly) }

    func count(in tab: Tab) -> Int { snapshot.count(in: tab, filter: filter, summaryOnly: summaryOnly) }

    func moveSelection(_ delta: Int) {
        let n = tab == .auto ? snapshot.autoActions.count : rows.count
        guard n > 0 else { return }
        selected = min(max(selected + delta, 0), n - 1)
    }

    /// The PR whose summary is open, as in the latest snapshot.
    var summaryPr: Pr? {
        guard let id = summaryID else { return nil }
        return snapshot.prs.first { $0.id == id }
    }

    func openSummary(_ pr: Pr) {
        summaryID = pr.id
        inlineMode = false
    }

    /// Space on the highlighted row.
    func openSummaryForSelected() {
        guard tab != .auto, rows.indices.contains(selected) else { return }
        openSummary(rows[selected])
    }

    func closeSummary() {
        summaryID = nil
        inlineMode = false
    }

    /// Esc: inline screen → summary → list.
    func back() {
        if inlineMode { inlineMode = false } else { closeSummary() }
    }

    private func draftKey(_ pr: Pr, _ v: Verdict) -> String { "\(pr.id)@\(v.reviewedSha)" }

    func draft(for pr: Pr, _ v: Verdict) -> InlineDraft {
        drafts[draftKey(pr, v)] ?? InlineDraft(verdict: v)
    }

    func setDraft(_ d: InlineDraft, for pr: Pr, _ v: Verdict) {
        drafts[draftKey(pr, v)] = d
    }

    /// Send the inline draft through `[submit_review]`.
    func sendInline(_ pr: Pr, _ v: Verdict) {
        let d = draft(for: pr, v)
        guard send(.submitReview(repo: pr.repo, number: pr.number, review: d.review(findings: v.findings))) else {
            return
        }
        drafts[draftKey(pr, v)] = nil
        inlineMode = false
    }

    /// Enter on the highlighted row.
    func activateSelected() {
        guard tab != .auto, rows.indices.contains(selected) else { return }
        activate(rows[selected])
    }

    /// `o` on the highlighted row.
    func runOnSelectForSelected() {
        guard tab != .auto, rows.indices.contains(selected) else { return }
        runOnSelect(rows[selected])
    }

    /// Click or Enter: open the PR's summary. Assigned PRs have no summary,
    /// so they get `[on_select]` instead.
    func activate(_ pr: Pr) {
        if pr.kind == "assigned" {
            runOnSelect(pr)
        } else {
            openSummary(pr)
        }
    }

    /// `o` or the context menu: `[on_select]` when the daemon has one (the
    /// TUI's Enter), otherwise open the PR in the browser.
    func runOnSelect(_ pr: Pr) {
        if snapshot.hasOnSelect {
            send(.select(repo: pr.repo, number: pr.number))
        } else {
            open(pr.url)
        }
    }

    func connect() {
        retry?.cancel()
        retry = nil
        do {
            let conn = try DaemonConnection(path: socketPath)
            conn.onMessage = { [weak self] msg in self?.handle(msg) }
            conn.onClose = { [weak self] in self?.lost("daemon との接続が切れました") }
            connection = conn
            conn.start()
        } catch {
            lost("daemon が動いていません（\(error)）")
        }
    }

    private func lost(_ why: String) {
        connection = nil
        if case .incompatible = link {} else { link = .down(why) }
        guard retry == nil else { return }
        retry = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            guard !Task.isCancelled, let self else { return }
            self.retry = nil
            self.connect()
        }
    }

    private func handle(_ msg: ServerMsg) {
        switch msg {
        case let .hello(version, pid):
            if version == protocolVersion {
                link = .connected(pid: pid)
            } else {
                link = .incompatible(version)
                connection?.close()
            }
        case .snapshot(let snap):
            snapshot = snap
            // The PR left the lists (merged, closed): back to the list.
            if summaryID != nil && summaryPr == nil { summaryID = nil }
            pollError = nil
            refreshing = false
            let n = tab == .auto ? snap.autoActions.count : rows.count
            if selected >= n { selected = max(n - 1, 0) }
        case .event(let event):
            if let n = GhrwKit.notice(for: event) { notifier.post(n) }
        case .pollError(let message):
            pollError = message
            refreshing = false
        case let .ack(ok, message):
            notice = ok ? message : "失敗: \(message)"
            if !ok { refreshing = false }
        case .unknown:
            break
        }
    }

    func refresh() {
        refreshing = true
        send(.refresh)
    }

    func run(action: String, on pr: Pr) {
        send(.runAction(repo: pr.repo, number: pr.number, action: action))
    }

    func addRule(_ target: RuleTarget, policy: String) {
        send(.addRule(target: target, policy: policy, reviewBy: reviewByDate()))
    }

    @discardableResult
    private func send(_ msg: ClientMsg) -> Bool {
        guard let connection, connection.send(msg) else {
            notice = "daemon につながっていません"
            refreshing = false
            return false
        }
        return true
    }

    func open(_ url: String) {
        if let u = URL(string: url) { NSWorkspace.shared.open(u) }
    }

    func open(_ url: URL) {
        NSWorkspace.shared.open(url)
    }
}
