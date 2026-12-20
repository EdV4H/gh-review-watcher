import AppKit
import GhrwKit
import ServiceManagement
import SwiftUI

@main
struct GhReviewWatcherBarApp: App {
    @StateObject private var model = BoardModel()

    init() {
        // No Dock icon, also when started with `swift run` (the bundle sets
        // LSUIElement).
        NSApplication.shared.setActivationPolicy(.accessory)
    }

    var body: some Scene {
        MenuBarExtra {
            BoardView(model: model)
        } label: {
            MenuBarLabel(model: model)
        }
        .menuBarExtraStyle(.window)
    }
}

/// The icon in the menu bar, with the number of PRs waiting on the viewer.
struct MenuBarLabel: View {
    @ObservedObject var model: BoardModel

    var body: some View {
        switch model.link {
        case .connected:
            let n = model.needsMeCount
            if n > 0 {
                Label("\(n)", systemImage: "arrow.triangle.pull").labelStyle(.titleAndIcon)
            } else {
                Image(systemName: "arrow.triangle.pull")
            }
        default:
            Image(systemName: "exclamationmark.arrow.triangle.2.circlepath")
        }
    }
}

/// Launch at login through SMAppService; only works from the .app bundle.
struct LoginItemToggle: View {
    @State private var enabled = SMAppService.mainApp.status == .enabled
    @State private var error: String?

    var body: some View {
        Toggle("ログイン時に起動", isOn: Binding(get: { enabled }, set: update))
            .toggleStyle(.checkbox)
            .disabled(Bundle.main.bundleIdentifier == nil)
            .help(error ?? "scripts/bundle.sh で作った .app から使えます")
    }

    private func update(_ on: Bool) {
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
        enabled = SMAppService.mainApp.status == .enabled
    }
}
