import Foundation
import XCTest

@testable import GhrwKit

/// `crates/ghrw-gui/fixtures/board.json`: which rows show, and in what order.
/// The Linux app's tests run the same cases, so the two lists stay alike.
final class SharedCasesTests: XCTestCase {
    private struct Cases: Decodable {
        var now: String
        var snapshot: Snapshot
        var cases: [Case]
    }

    private struct Case: Decodable {
        var name: String
        var tab: String
        var filter: String?
        var summary_only: Bool?
        var text: String?
        var author: String?
        var repo: String?
        var rows: [String]
        var authors: [String]?
        var repos: [String]?
    }

    func testSharedCases() throws {
        let file = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()  // GhrwKitTests
            .deletingLastPathComponent()  // Tests
            .deletingLastPathComponent()  // macos
            .deletingLastPathComponent()  // gui
            .deletingLastPathComponent()  // repo root
            .appendingPathComponent("crates/ghrw-gui/fixtures/board.json")
        let c = try JSONDecoder().decode(Cases.self, from: Data(contentsOf: file))
        let now = try XCTUnwrap(parseTime(c.now))
        let words = { (choices: [NarrowChoice]) in choices.map { "\($0.name) \($0.count)" } }
        XCTAssertFalse(c.cases.isEmpty)
        for one in c.cases {
            let tab = try XCTUnwrap(Tab(rawValue: one.tab), one.name)
            let filter = try XCTUnwrap(TimeFilter(rawValue: one.filter ?? "all"), one.name)
            let summaryOnly = one.summary_only ?? false
            let narrow = Narrow(text: one.text ?? "", author: one.author, repo: one.repo)
            let rows = tab == .auto
                ? c.snapshot.autoRows(narrow: narrow).map { "\($0.repo)#\($0.number)" }
                : c.snapshot.rows(in: tab, filter: filter, summaryOnly: summaryOnly, narrow: narrow, now: now)
                    .map { "\($0.repo)#\($0.number)" }
            XCTAssertEqual(rows, one.rows, one.name)
            XCTAssertEqual(
                c.snapshot.count(in: tab, filter: filter, summaryOnly: summaryOnly, narrow: narrow, now: now),
                rows.count, one.name)
            if let want = one.authors {
                let got = c.snapshot.authors(in: tab, filter: filter, summaryOnly: summaryOnly,
                                             narrow: narrow, now: now)
                XCTAssertEqual(words(got), want, one.name)
            }
            if let want = one.repos {
                let got = c.snapshot.repos(in: tab, filter: filter, summaryOnly: summaryOnly,
                                           narrow: narrow, now: now)
                XCTAssertEqual(words(got), want, one.name)
            }
        }
    }
}
