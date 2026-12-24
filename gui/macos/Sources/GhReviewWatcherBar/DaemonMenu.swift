import GhrwKit
import ServiceManagement
import SwiftUI

/// The daemon's state in the footer; clicking it opens the controls.
struct DaemonMenu: View {
    @ObservedObject var model: BoardModel

    var body: some View {
        let facts = model.daemonFacts
        Menu {
            if facts.isForeign {
                Text("アプリの外で起動した daemon です。再起動や停止は、起動した場所でしてください")
                Divider()
            }
            Button("再接続") { model.reconnect() }
                .disabled(facts.busy != nil)
            if facts.service != .notBundled && !facts.isForeign {
                if facts.canStart {
                    Button("起動") { model.startDaemon() }
                } else {
                    Button("再起動") { model.ask(.restart) }
                        .disabled(!facts.canRestart)
                }
            }
            if facts.canStop {
                Button("停止（ログイン時の起動もやめる）") { model.ask(.stop) }
            }
            if facts.service == .needsApproval {
                Button("システム設定で許可する…") { SMAppService.openSystemSettingsLoginItems() }
            }
            Divider()
            Button("ログを開く") { model.openLog() }
        } label: {
            HStack(spacing: 4) {
                Circle().fill(model.daemonState.tone.color).frame(width: 7, height: 7)
                Text(model.daemonState.label)
                Image(systemName: "chevron.down").imageScale(.small).foregroundStyle(.secondary)
            }
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(Color.primary.opacity(0.07), in: Capsule())
            .contentShape(Capsule())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("daemon の状態。クリックで再接続・再起動など")
    }
}

extension DaemonState.Tone {
    var color: Color {
        switch self {
        case .good: return .green
        case .busy: return .blue
        case .warning: return .orange
        case .bad: return .red
        case .off: return .gray
        }
    }
}

/// Asked in the footer before cutting off work in progress.
struct DaemonConfirm: View {
    let command: BoardModel.DaemonCommand
    @ObservedObject var model: BoardModel

    var body: some View {
        HStack {
            Text("まとめの作成など、実行中のものも止まります。").foregroundStyle(.orange)
            Spacer()
            Button(command == .restart ? "再起動する" : "停止する") { model.perform(command) }
            Button("やめる") { model.daemonConfirm = nil }
        }
    }
}

/// In place of the list while there is no daemon to get it from.
struct DaemonDown: View {
    let why: String
    @ObservedObject var model: BoardModel

    var body: some View {
        let facts = model.daemonFacts
        VStack(spacing: 10) {
            Placeholder(text: model.daemonState == .disconnected ? why : "daemon: \(model.daemonState.label)",
                        detail: detail)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                if facts.service == .needsApproval {
                    Button("システム設定で許可する…") { SMAppService.openSystemSettingsLoginItems() }
                } else if facts.canStart {
                    Button("起動") { model.startDaemon() }
                } else if facts.canRestart {
                    Button("再起動") { model.ask(.restart) }
                }
                Button("再接続") { model.reconnect() }
                    .disabled(facts.busy != nil)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var detail: String? {
        switch model.daemonFacts.service {
        case .notBundled: return "`gh-review-watcher daemon` を起動してください。3 秒ごとにつなぎ直します。"
        case .off: return "PR の取得は daemon がします。「起動」で動かすと、ログイン時にも起動します。"
        case .needsApproval: return "ログイン項目で gh-review-watcher を許可すると動きます。"
        case .on: return "3 秒ごとにつなぎ直しています。"
        }
    }
}
