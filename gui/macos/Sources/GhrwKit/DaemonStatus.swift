import Foundation

/// How the daemon is doing, in the one word the footer shows.
public enum DaemonState: Equatable {
    case connecting
    case connected
    /// Connected, but the last poll failed.
    case fetchFailing
    /// Connected, but no poll has finished for longer than one can take.
    case stalled
    case disconnected
    /// The app's own daemon is switched off.
    case stopped
    case needsApproval
    case incompatible
    case starting
    case restarting

    public enum Tone: Equatable { case good, busy, warning, bad, off }

    public var label: String {
        switch self {
        case .connecting: return "接続しています…"
        case .connected: return "接続中"
        case .fetchFailing: return "取得に失敗"
        case .stalled: return "取得が止まっています"
        case .disconnected: return "切断"
        case .stopped: return "停止中"
        case .needsApproval: return "許可待ち"
        case .incompatible: return "版が違います"
        case .starting: return "起動しています…"
        case .restarting: return "再起動しています…"
        }
    }

    public var tone: Tone {
        switch self {
        case .connected: return .good
        case .connecting, .starting, .restarting: return .busy
        case .fetchFailing, .stalled, .needsApproval, .incompatible: return .warning
        case .disconnected: return .bad
        case .stopped: return .off
        }
    }
}

/// Everything the state and the available controls are decided from.
public struct DaemonFacts: Equatable {
    public enum Link: Equatable { case connecting, connected, down, incompatible }

    /// The daemon inside the .app, as launchd knows it.
    public enum Service: Equatable { case notBundled, off, on, needsApproval }

    public enum Busy: Equatable { case starting, restarting }

    public var link: Link
    public var service: Service
    /// The app is starting or restarting the daemon right now.
    public var busy: Busy?
    /// The daemon on the socket is the one from an .app; nil when unknown.
    public var ownedByApp: Bool?
    public var pollFailed: Bool
    /// The last poll that worked.
    public var polledAt: Date?
    public var connectedAt: Date?
    /// Polls do not run while the Mac sleeps.
    public var wokeAt: Date?
    /// Seconds between polls; 0 when the daemon is too old to say.
    public var interval: TimeInterval

    public init(link: Link = .connecting, service: Service = .notBundled, busy: Busy? = nil,
                ownedByApp: Bool? = nil, pollFailed: Bool = false, polledAt: Date? = nil,
                connectedAt: Date? = nil, wokeAt: Date? = nil, interval: TimeInterval = 0) {
        self.link = link
        self.service = service
        self.busy = busy
        self.ownedByApp = ownedByApp
        self.pollFailed = pollFailed
        self.polledAt = polledAt
        self.connectedAt = connectedAt
        self.wokeAt = wokeAt
        self.interval = interval
    }

    /// The longest one poll takes: each `gh` call gives up after a minute,
    /// and a search is tried at up to three sizes.
    static let longestPoll: TimeInterval = 300
    static let defaultInterval: TimeInterval = 120

    public func state(now: Date = Date()) -> DaemonState {
        switch busy {
        case .starting: return .starting
        case .restarting: return .restarting
        case nil: break
        }
        switch link {
        case .connecting: return .connecting
        case .incompatible: return .incompatible
        case .down:
            switch service {
            case .needsApproval: return .needsApproval
            case .off: return .stopped
            case .on, .notBundled: return .disconnected
            }
        case .connected:
            if pollFailed { return .fetchFailing }
            guard let since = [polledAt ?? connectedAt, wokeAt].compactMap({ $0 }).max() else {
                return .connected
            }
            let limit = (interval > 0 ? interval : Self.defaultInterval) + Self.longestPoll
            return now.timeIntervalSince(since) > limit ? .stalled : .connected
        }
    }

    private var hasDaemon: Bool { link == .connected || link == .incompatible }

    /// Someone started this daemon themselves (a terminal, their own launchd
    /// plist); it is not the app's to stop.
    public var isForeign: Bool { hasDaemon && ownedByApp == false }

    /// Starting next to a running daemon would only fail: one socket.
    public var canStart: Bool { busy == nil && service == .off && !hasDaemon }
    public var canRestart: Bool { busy == nil && service == .on && !isForeign }
    public var canStop: Bool { busy == nil && (service == .on || service == .needsApproval) }
}

/// Whether the executable at `path` is a daemon inside an .app.
public func isAppDaemon(path: String) -> Bool {
    path.hasSuffix(".app/Contents/MacOS/gh-review-watcher")
}
