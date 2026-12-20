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
    @Published var tab: Tab = .today

    private var connection: DaemonConnection?
    private var retry: Task<Void, Never>?
    private let notifier = Notifier()
    let socketPath = daemonSocketPath()

    init() {
        notifier.requestPermission()
        connect()
    }

    var needsMeCount: Int { snapshot.count(in: .today) }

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
            pollError = nil
        case .event(let event):
            if let n = GhrwKit.notice(for: event) { notifier.post(n) }
        case .pollError(let message):
            pollError = message
        case let .ack(ok, message):
            notice = ok ? message : "失敗: \(message)"
        case .unknown:
            break
        }
    }

    func refresh() { send(.refresh) }

    func run(action: String, on pr: Pr) {
        send(.runAction(repo: pr.repo, number: pr.number, action: action))
    }

    func addRule(_ target: RuleTarget, policy: String) {
        send(.addRule(target: target, policy: policy, reviewBy: reviewByDate()))
    }

    private func send(_ msg: ClientMsg) {
        guard let connection, connection.send(msg) else {
            notice = "daemon につながっていません"
            return
        }
    }

    func open(_ url: String) {
        if let u = URL(string: url) { NSWorkspace.shared.open(u) }
    }
}
