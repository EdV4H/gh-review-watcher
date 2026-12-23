import CoreGraphics

/// One screen, as far as the menu bar is concerned.
public struct MenuBarScreen: Equatable {
    public var frame: CGRect
    /// The horizontal range the camera housing covers, if there is one.
    public var notch: ClosedRange<CGFloat>?

    public init(frame: CGRect, notch: ClosedRange<CGFloat>? = nil) {
        self.frame = frame
        self.notch = notch
    }
}

/// Whether a menu bar icon at `icon` can be seen: wholly on one screen and
/// clear of the notch. macOS gives no answer to "did my icon fit", and with
/// many icons the ones that do not fit end up off screen or behind the notch.
public func menuBarIconFits(_ icon: CGRect, on screens: [MenuBarScreen]) -> Bool {
    guard icon.width > 0 else { return false }
    return screens.contains { s in
        guard icon.midY >= s.frame.minY, icon.midY <= s.frame.maxY,
              icon.minX >= s.frame.minX, icon.maxX <= s.frame.maxX
        else { return false }
        guard let notch = s.notch else { return true }
        return icon.maxX <= notch.lowerBound || icon.minX >= notch.upperBound
    }
}
