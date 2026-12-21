import AppKit
import Combine
import GhrwKit
import ServiceManagement
import SwiftUI

@main
struct GhReviewWatcherBarApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate

    var body: some Scene {
        // Everything lives in the status item; see AppDelegate.
        Settings { EmptyView() }
    }
}

/// The menu bar item and its popover. Not a SwiftUI `MenuBarExtra`, because
/// that cannot be opened from code, and the global shortcut needs to.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let model = BoardModel()
    private var statusItem: NSStatusItem?
    private let popover = NSPopover()
    private var hotKey: GlobalHotKey?
    private var watch: AnyCancellable?

    /// `defaults write io.github.edv4h.gh-review-watcher.bar hotkey "cmd+shift+p"`
    static let hotkeyDefaultsKey = "hotkey"

    func applicationDidFinishLaunching(_ notification: Notification) {
        // No Dock icon, also when started with `swift run` (the bundle sets
        // LSUIElement).
        NSApp.setActivationPolicy(.accessory)
        DaemonAgent.setUpOnFirstLaunch(socketPath: model.socketPath)

        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.target = self
        item.button?.action = #selector(togglePopover)
        statusItem = item

        popover.behavior = .transient
        popover.animates = false
        let host = NSHostingController(rootView: BoardView(model: model))
        // Let the popover follow the SwiftUI view's size.
        host.sizingOptions = .preferredContentSize
        popover.contentViewController = host

        updateLabel()
        // objectWillChange fires before the change; read it on the next turn.
        watch = model.objectWillChange
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.updateLabel() }

        registerHotKey()
    }

    private func registerHotKey() {
        let text = UserDefaults.standard.string(forKey: Self.hotkeyDefaultsKey) ?? defaultHotkey
        guard let spec = parseHotkey(text) else {
            model.hotkeyHint = "ショートカット「\(text)」が読めません（例: ctrl+opt+p）"
            return
        }
        hotKey = GlobalHotKey(spec) { [weak self] in self?.togglePopover() }
        model.hotkeyHint = hotKey == nil
            ? "ショートカット \(spec.display) はほかのアプリが使っています"
            : "\(spec.display) で開閉"
    }

    @objc func togglePopover() {
        if popover.isShown {
            popover.performClose(nil)
            return
        }
        guard let button = statusItem?.button else { return }
        // Come to the front so the popover takes keys (j/k, Enter, ...).
        NSApp.activate(ignoringOtherApps: true)
        popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        popover.contentViewController?.view.window?.makeKey()
    }

    /// The icon, with the number of PRs waiting on the viewer.
    private func updateLabel() {
        guard let button = statusItem?.button else { return }
        let symbol: String
        var title = ""
        switch model.link {
        case .connected:
            symbol = "arrow.triangle.pull"
            let n = model.needsMeCount
            if n > 0 { title = " \(n)" }
        default:
            symbol = "exclamationmark.arrow.triangle.2.circlepath"
        }
        let image = NSImage(systemSymbolName: symbol, accessibilityDescription: "gh-review-watcher")
        image?.isTemplate = true
        button.image = image
        button.imagePosition = title.isEmpty ? .imageOnly : .imageLeading
        button.title = title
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
