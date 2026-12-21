import Foundation

/// A global shortcut such as `ctrl+opt+p`, in Carbon's terms
/// (`RegisterEventHotKey`), so the app needs no accessibility permission.
public struct HotkeySpec: Equatable {
    /// Carbon virtual key code (`kVK_ANSI_*`).
    public var keyCode: UInt32
    /// Carbon modifier flags (`cmdKey`, `optionKey`, ...).
    public var modifiers: UInt32
    /// For display, like `⌃⌥P`.
    public var display: String
}

/// The shortcut used when none is set.
public let defaultHotkey = "ctrl+opt+p"

// Carbon's modifier bits (Events.h), kept here so GhrwKit needs no Carbon.
let carbonCmd: UInt32 = 1 << 8
let carbonShift: UInt32 = 1 << 9
let carbonOption: UInt32 = 1 << 11
let carbonControl: UInt32 = 1 << 12

private let keyCodes: [String: UInt32] = [
    "a": 0x00, "s": 0x01, "d": 0x02, "f": 0x03, "h": 0x04, "g": 0x05, "z": 0x06, "x": 0x07,
    "c": 0x08, "v": 0x09, "b": 0x0B, "q": 0x0C, "w": 0x0D, "e": 0x0E, "r": 0x0F, "y": 0x10,
    "t": 0x11, "1": 0x12, "2": 0x13, "3": 0x14, "4": 0x15, "6": 0x16, "5": 0x17, "9": 0x19,
    "7": 0x1A, "8": 0x1C, "0": 0x1D, "o": 0x1F, "u": 0x20, "i": 0x22, "p": 0x23, "l": 0x25,
    "j": 0x26, "k": 0x28, "n": 0x2D, "m": 0x2E, "space": 0x31,
]

/// Parse `ctrl+opt+p`, `cmd+shift+space`, `⌃⌥P` and the like. Needs at least
/// one modifier, so a plain key never stops working in other apps.
public func parseHotkey(_ text: String) -> HotkeySpec? {
    var parts: [String] = []
    for raw in text.lowercased().split(separator: "+") {
        var token = String(raw).trimmingCharacters(in: .whitespaces)
        // Symbols may be written together, like "⌃⌥p".
        while let first = token.first, "⌘⌃⌥⇧".contains(first) {
            parts.append(String(first))
            token.removeFirst()
        }
        if !token.isEmpty { parts.append(token) }
    }
    guard let key = parts.popLast(), let code = keyCodes[key] else { return nil }
    var mods: UInt32 = 0
    for p in parts {
        switch p {
        case "cmd", "command", "⌘": mods |= carbonCmd
        case "ctrl", "control", "⌃": mods |= carbonControl
        case "opt", "option", "alt", "⌥": mods |= carbonOption
        case "shift", "⇧": mods |= carbonShift
        default: return nil
        }
    }
    guard mods != 0 else { return nil }
    var display = ""
    if mods & carbonControl != 0 { display += "⌃" }
    if mods & carbonOption != 0 { display += "⌥" }
    if mods & carbonShift != 0 { display += "⇧" }
    if mods & carbonCmd != 0 { display += "⌘" }
    display += key == "space" ? "Space" : key.uppercased()
    return HotkeySpec(keyCode: code, modifiers: mods, display: display)
}
