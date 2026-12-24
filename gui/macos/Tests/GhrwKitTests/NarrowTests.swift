import XCTest

@testable import GhrwKit

final class NarrowTests: XCTestCase {
    private let snap = Snapshot(prs: [
        Pr(repo: "acme/web", number: 4324, title: "Fix the recap", author: "alice", labels: ["bug"],
           status: "new", statusLabel: "新着", needsMe: true),
        Pr(repo: "acme/web", number: 432, title: "Bump deps", author: "alice-bot",
           status: "new", needsMe: true),
        Pr(repo: "acme/api", number: 7, title: "Recap API", author: "bob", status: "new", needsMe: true),
    ], autoActions: [
        AutoAction(at: "1", repo: "acme/web", number: 4324, action: "approve", policy: "p", rule: "r",
                   sha: "s", note: ""),
        AutoAction(at: "2", repo: "acme/old", number: 1, action: "comment", policy: "p", rule: "r",
                   sha: "s", note: ""),
    ])

    private func numbers(_ n: Narrow) -> [UInt64] {
        snap.rows(in: .today, narrow: n).map(\.number).sorted()
    }

    func testWordsMatchAnyFieldAndAllMustMatch() {
        XCTAssertEqual(numbers(Narrow(text: "recap")), [7, 4324])
        XCTAssertEqual(numbers(Narrow(text: " recap  ALICE ")), [4324])
        XCTAssertEqual(numbers(Narrow(text: "bug")), [4324])
        XCTAssertEqual(numbers(Narrow(text: "新着")), [4324])
        XCTAssertEqual(numbers(Narrow(text: "api")), [7])
        XCTAssertEqual(numbers(Narrow(text: "nothing")), [])
        XCTAssertEqual(numbers(Narrow(text: "  ")), [7, 432, 4324])
        XCTAssertTrue(Narrow(text: "  ").isEmpty)
    }

    func testNumbersMatchFromTheStart() {
        XCTAssertEqual(numbers(Narrow(text: "432")), [432, 4324])
        XCTAssertEqual(numbers(Narrow(text: "#4324")), [4324])
        XCTAssertEqual(numbers(Narrow(text: "#24")), [])
    }

    func testAuthorAndRepoAreExact() {
        XCTAssertEqual(numbers(Narrow(author: "alice")), [4324], "not alice-bot")
        XCTAssertEqual(numbers(Narrow(author: "Alice", repo: "acme/web")), [4324])
        XCTAssertEqual(numbers(Narrow(author: "alice", repo: "acme/api")), [])
        XCTAssertEqual(snap.count(in: .today, narrow: Narrow(repo: "acme/web")), 2)
    }

    func testChoicesIgnoreTheirOwnFilter() {
        let n = Narrow(author: "alice", repo: "acme/web")
        XCTAssertEqual(snap.authors(in: .today, narrow: n).map(\.name), ["alice", "alice-bot"])
        XCTAssertEqual(snap.repos(in: .today, narrow: n), [NarrowChoice(name: "acme/web", count: 1)])
        XCTAssertEqual(snap.repos(in: .today),
                       [NarrowChoice(name: "acme/web", count: 2), NarrowChoice(name: "acme/api", count: 1)])
    }

    func testTheHistoryIsNarrowedToo() {
        XCTAssertEqual(snap.count(in: .auto), 2)
        XCTAssertEqual(snap.autoRows(narrow: Narrow(author: "alice")).map(\.number), [4324])
        XCTAssertEqual(snap.autoRows(narrow: Narrow(text: "old")).map(\.number), [1])
        XCTAssertEqual(snap.count(in: .auto, narrow: Narrow(repo: "acme/old")), 1)
        XCTAssertEqual(snap.authors(in: .auto), [NarrowChoice(name: "alice", count: 1)])
    }

    func testRepoName() {
        XCTAssertEqual(snap.prs[0].repoName, "web")
    }
}
