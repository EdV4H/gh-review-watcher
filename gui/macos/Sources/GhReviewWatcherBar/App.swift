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
    /// Stands in for the popover while the icon is hidden.
    private var panel: BoardPanel?
    private var hotKey: GlobalHotKey?
    private var watch: AnyCancellable?

    /// `defaults write io.github.edv4h.gh-review-watcher.bar hotkey "cmd+shift+p"`
    static let hotkeyDefaultsKey = "hotkey"

    func applicationDidFinishLaunching(_ notification: Notification) {
        // No Dock icon, also when started with `swift run` (the bundle sets
        // LSUIElement).
        NSApp.setActivationPolicy(.accessory)
        let firstLaunch = DaemonAgent.setUpOnFirstLaunch(socketPath: model.socketPath)

        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.target = self
        item.button?.action = #selector(iconClicked)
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

        if firstLaunch {
            // A menu bar app gives no other sign that it started. Wait for
            // the icon to get its place, which decides where the board opens.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.7) { [weak self] in self?.open() }
        }
    }

    /// Opening the app again (Finder, Spotlight, `open`) while it runs.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        open()
        return false
    }

    /// The panel goes away like the popover does, when another app is used.
    func applicationDidResignActive(_ notification: Notification) {
        panel?.close()
    }

    private func registerHotKey() {
        let text = UserDefaults.standard.string(forKey: Self.hotkeyDefaultsKey) ?? defaultHotkey
        guard let spec = parseHotkey(text) else {
            model.hotkeyHint = "ショートカット「\(text)」が読めません（例: ctrl+opt+p）"
            return
        }
        hotKey = GlobalHotKey(spec) { [weak self] in self?.toggle() }
        model.hotkeyHint = hotKey == nil
            ? "ショートカット \(spec.display) はほかのアプリが使っています"
            : "\(spec.display) で開閉"
    }

    private var isOpen: Bool { popover.isShown || panel?.isVisible == true }

    private func close() {
        if popover.isShown { popover.performClose(nil) }
        panel?.close()
    }

    /// The global shortcut.
    private func toggle() {
        if isOpen { close() } else { open() }
    }

    /// A click proves the icon is there, so this never needs the panel.
    @objc private func iconClicked() {
        if isOpen { close() } else { showPopover() }
    }

    /// Under the icon, or in a panel when the icon cannot be seen.
    private func open() {
        guard !isOpen else { return }
        model.searching = false
        if iconIsVisible {
            showPopover()
        } else {
            NSApp.activate(ignoringOtherApps: true)
            let panel = self.panel ?? BoardPanel(model: model)
            self.panel = panel
            panel.present()
        }
    }

    private func showPopover() {
        guard let button = statusItem?.button else { return }
        model.searching = false
        // Come to the front so the popover takes keys (j/k, Enter, ...).
        NSApp.activate(ignoringOtherApps: true)
        popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        popover.contentViewController?.view.window?.makeKey()
    }

    private var iconIsVisible: Bool {
        guard let window = statusItem?.button?.window,
              window.occlusionState.contains(.visible)
        else { return false }
        let screens = NSScreen.screens.map { screen in
            var notch: ClosedRange<CGFloat>?
            if let left = screen.auxiliaryTopLeftArea, let right = screen.auxiliaryTopRightArea,
               left.maxX < right.minX {
                notch = left.maxX...right.minX
            }
            return MenuBarScreen(frame: screen.frame, notch: notch)
        }
        return menuBarIconFits(window.frame, on: screens)
    }

    /// The icon, with the number of PRs waiting on the viewer.
    private func updateLabel() {
        guard let button = statusItem?.button else { return }
        let symbol: String
        var title = ""
        switch model.daemonState {
        case .connected: symbol = "arrow.triangle.pull"
        default: symbol = "exclamationmark.arrow.triangle.2.circlepath"
        }
        if case .connected = model.link, model.needsMeCount > 0 {
            title = " \(model.needsMeCount)"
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
