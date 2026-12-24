import Darwin
import Foundation
import GhrwKit
import ServiceManagement

/// The daemon that ships inside the .app (`Contents/MacOS/gh-review-watcher`),
/// run by launchd through `Contents/Library/LaunchAgents/<label>.plist`.
/// `scripts/bundle.sh` puts both there.
enum DaemonAgent {
    static let label = "io.github.edv4h.gh-review-watcher.agent"
    static let service = SMAppService.agent(plistName: "\(label).plist")
    private static let firstLaunchKey = "daemonAgentSetUp"

    /// The bundle has the daemon (not the case for `swift run`).
    static var isBundled: Bool {
        guard Bundle.main.bundleIdentifier != nil else { return false }
        let exe = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/gh-review-watcher").path
        return FileManager.default.isExecutableFile(atPath: exe)
    }

    static var serviceState: DaemonFacts.Service {
        guard isBundled else { return .notBundled }
        switch service.status {
        case .enabled: return .on
        case .requiresApproval: return .needsApproval
        default: return .off
        }
    }

    /// On the very first launch, start the bundled daemon unless one is
    /// already serving the socket (someone running their own). Later
    /// launches leave the choice made in the menu alone. Returns whether
    /// this was that first launch.
    static func setUpOnFirstLaunch(socketPath: String) -> Bool {
        let defaults = UserDefaults.standard
        guard isBundled, !defaults.bool(forKey: firstLaunchKey) else { return false }
        defaults.set(true, forKey: firstLaunchKey)
        if !socketAnswers(socketPath) { try? service.register() }
        return true
    }

    /// Something accepts connections on the socket.
    static func socketAnswers(_ path: String) -> Bool {
        guard let conn = try? DaemonConnection(path: path) else { return false }
        conn.close()
        return true
    }

    /// Whether process `pid` is a daemon from an .app; nil when macOS does
    /// not say (for one, its file is gone after an update).
    static func ownsProcess(_ pid: UInt32) -> Bool? {
        var buf = [CChar](repeating: 0, count: 4096)
        guard proc_pidpath(pid_t(pid), &buf, UInt32(buf.count)) > 0 else { return nil }
        return isAppDaemon(path: String(cString: buf))
    }

    /// Have launchd kill the agent if it runs and start it again.
    static func kickstart() async -> Bool {
        await withCheckedContinuation { done in
            DispatchQueue.global().async {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/bin/launchctl")
                p.arguments = ["kickstart", "-k", "gui/\(getuid())/\(label)"]
                p.standardOutput = FileHandle.nullDevice
                p.standardError = FileHandle.nullDevice
                do {
                    try p.run()
                    p.waitUntilExit()
                    done.resume(returning: p.terminationStatus == 0)
                } catch {
                    done.resume(returning: false)
                }
            }
        }
    }

    /// Register from scratch: launchd can refuse to start an agent whose
    /// app was replaced since it was registered.
    static func registerAgain() async throws {
        try await service.unregister()
        // launchd needs a moment to forget the old one.
        try await Task.sleep(nanoseconds: 1_000_000_000)
        try service.register()
    }
}
