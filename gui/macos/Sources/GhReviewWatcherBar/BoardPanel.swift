import AppKit
import SwiftUI

/// The board in a window of its own, for when the menu bar icon has no room
/// to show and there is nothing to hang the popover on.
@MainActor
final class BoardPanel: NSPanel {
    init(model: BoardModel) {
        super.init(contentRect: .zero, styleMask: [.titled, .closable], backing: .buffered, defer: true)
        title = "gh-review-watcher"
        subtitle = "メニューバーにアイコンが出ていないので、ここに開きました"
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        level = .floating
        collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        let host = NSHostingController(rootView: BoardView(model: model))
        host.sizingOptions = .preferredContentSize
        contentViewController = host
    }

    override var canBecomeKey: Bool { true }

    /// Esc, when the board itself has no use for it.
    override func cancelOperation(_ sender: Any?) {
        close()
    }

    /// Open near the top of the screen in use, where the popover would be.
    func present() {
        if let view = contentViewController?.view {
            view.layoutSubtreeIfNeeded()
            setContentSize(view.fittingSize)
        }
        if let area = NSScreen.main?.visibleFrame {
            setFrameTopLeftPoint(NSPoint(x: area.midX - frame.width / 2, y: area.maxY - 40))
        }
        makeKeyAndOrderFront(nil)
    }
}
