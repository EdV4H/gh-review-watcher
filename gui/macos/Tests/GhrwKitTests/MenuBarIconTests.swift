import CoreGraphics
import XCTest

@testable import GhrwKit

final class MenuBarIconTests: XCTestCase {
    private let laptop = MenuBarScreen(frame: CGRect(x: 0, y: 0, width: 1512, height: 982), notch: 663...848)
    private let external = MenuBarScreen(frame: CGRect(x: 1512, y: 0, width: 1920, height: 1080))

    private func icon(_ x: CGFloat, y: CGFloat = 950, width: CGFloat = 40) -> CGRect {
        CGRect(x: x, y: y, width: width, height: 32)
    }

    func testVisibleBesideTheNotch() {
        XCTAssertTrue(menuBarIconFits(icon(1000), on: [laptop]))
        XCTAssertTrue(menuBarIconFits(icon(848), on: [laptop]))
    }

    func testHiddenBehindTheNotch() {
        XCTAssertFalse(menuBarIconFits(icon(700), on: [laptop]))
        XCTAssertFalse(menuBarIconFits(icon(830), on: [laptop]), "partly covered")
    }

    func testHiddenOffScreen() {
        XCTAssertFalse(menuBarIconFits(icon(-60), on: [laptop]))
        XCTAssertFalse(menuBarIconFits(icon(1000, y: -40), on: [laptop]))
        XCTAssertFalse(menuBarIconFits(icon(1000, width: 0), on: [laptop]))
        XCTAssertFalse(menuBarIconFits(icon(1000), on: []))
    }

    func testAnyScreenWillDo() {
        XCTAssertTrue(menuBarIconFits(icon(2200, y: 1050), on: [laptop, external]))
    }
}
