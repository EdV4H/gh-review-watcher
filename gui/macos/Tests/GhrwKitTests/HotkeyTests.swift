import XCTest

@testable import GhrwKit

final class HotkeyTests: XCTestCase {
    func testParsesNamesAndSymbols() {
        let p = parseHotkey(defaultHotkey)
        XCTAssertEqual(p, HotkeySpec(keyCode: 0x23, modifiers: carbonControl | carbonOption, display: "⌃⌥P"))
        XCTAssertEqual(parseHotkey("⌃⌥P"), p)
        XCTAssertEqual(parseHotkey(" Control + Option + p "), p)
        XCTAssertEqual(parseHotkey("cmd+shift+space")?.display, "⇧⌘Space")
        XCTAssertEqual(parseHotkey("cmd+shift+space")?.keyCode, 0x31)
    }

    func testRejectsPlainKeysAndUnknownNames() {
        XCTAssertNil(parseHotkey("p"))
        XCTAssertNil(parseHotkey("hyper+p"))
        XCTAssertNil(parseHotkey("ctrl+f13"))
        XCTAssertNil(parseHotkey(""))
    }
}
