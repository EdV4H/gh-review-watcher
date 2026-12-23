import Foundation
import GhrwKit
import ServiceManagement
import SwiftUI

/// The daemon that ships inside the .app (`Contents/MacOS/gh-review-watcher`),
/// run by launchd through `Contents/Library/LaunchAgents/<plistName>`.
/// `scripts/bundle.sh` puts both there.
enum DaemonAgent {
    static let plistName = "io.github.edv4h.gh-review-watcher.agent.plist"
    static let service = SMAppService.agent(plistName: plistName)
    private static let firstLaunchKey = "daemonAgentSetUp"

    /// The bundle has the daemon (not the case for `swift run`).
    static var isBundled: Bool {
        guard Bundle.main.bundleIdentifier != nil else { return false }
        let exe = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/gh-review-watcher").path
        return FileManager.default.isExecutableFile(atPath: exe)
    }

    /// On the very first launch, start the bundled daemon unless one is
    /// already serving the socket (someone running their own). Later
    /// launches leave the choice made with the toggle alone. Returns whether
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
}

/// Footer toggle for the bundled daemon.
struct DaemonAgentToggle: View {
    @State private var status = DaemonAgent.service.status
    @State private var error: String?

    var body: some View {
        if DaemonAgent.isBundled {
            HStack(spacing: 4) {
                Toggle("daemon を動かす", isOn: Binding(get: { status == .enabled || status == .requiresApproval },
                                                     set: update))
                    .toggleStyle(.checkbox)
                    .help(error ?? "アプリに入っている daemon を launchd で常駐させます（ログイン時にも起動）")
                if status == .requiresApproval {
                    Button("許可する…") { SMAppService.openSystemSettingsLoginItems() }
                        .help("システム設定 › 一般 › ログイン項目 で gh-review-watcher を許可してください")
                }
            }
        }
    }

    private func update(_ on: Bool) {
        do {
            if on { try DaemonAgent.service.register() } else { try DaemonAgent.service.unregister() }
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
        status = DaemonAgent.service.status
    }
}
