import Foundation
import XCTest

@testable import GhrwKit

final class BoardTests: XCTestCase {
    private func pr(_ n: UInt64, kind: String = "review", status: String?, needsMe: Bool = false,
                    updated: String = "2026-12-20T00:00:00Z") -> Pr {
        Pr(repo: "o/r", number: n, updatedAt: updated, kind: kind, status: status, needsMe: needsMe)
    }

    func testTabsSplitByKindAndSortNeedsMeFirst() {
        let snap = Snapshot(prs: [
            pr(1, status: "waiting_author"),
            pr(2, status: "decide", needsMe: true),
            pr(3, kind: "mine", status: "ci_failed", needsMe: true),
            pr(4, kind: "mine", status: "ready"),
            pr(5, kind: "assigned", status: nil),
            pr(6, status: "new", needsMe: true, updated: "2026-12-19T00:00:00Z"),
            pr(7, status: "new", needsMe: true, updated: "2026-12-20T05:00:00Z"),
        ])
        XCTAssertEqual(snap.rows(in: .today).map(\.number), [7, 6, 2, 3])
        XCTAssertEqual(snap.rows(in: .review).map(\.number), [7, 6, 2, 1, 5])
        XCTAssertEqual(snap.rows(in: .mine).map(\.number), [3, 4])
        XCTAssertEqual(snap.count(in: .today), 4)
        XCTAssertEqual(snap.count(in: .auto), 0)
    }

    func testSummaryOnlyKeepsFinishedReviews() {
        func with(_ n: UInt64, _ state: String?) -> Pr {
            var p = pr(n, status: "decide", needsMe: true)
            p.verdict = state.map { Verdict(state: $0) }
            return p
        }
        let snap = Snapshot(prs: [with(1, "done"), with(2, "reviewing"), with(3, nil), with(4, "skipped")])
        XCTAssertEqual(snap.count(in: .review), 4)
        XCTAssertEqual(snap.rows(in: .review, summaryOnly: true).map(\.number).sorted(), [1, 4])
        XCTAssertEqual(snap.count(in: .review, summaryOnly: true), 2)
    }

    func testTimeFilterKeepsRecentAndUnreadableTimes() {
        let now = parseTime("2026-12-20T12:00:00Z")!
        let snap = Snapshot(prs: [
            pr(1, status: "new", needsMe: true, updated: "2026-12-20T00:00:00Z"),  // 12h
            pr(2, status: "new", needsMe: true, updated: "2026-12-16T00:00:00Z"),  // 4.5d
            pr(3, status: "new", needsMe: true, updated: "2026-11-01T00:00:00Z"),  // old
            // Sorts first: "?" is after "2" in the string order used for times.
            pr(4, status: "new", needsMe: true, updated: "?"),
        ], autoActions: [AutoAction(at: "x", repo: "o/r", number: 1, action: "approve",
                                    policy: "p", rule: "r", sha: "s", note: "")])
        XCTAssertEqual(snap.rows(in: .today, filter: .day, now: now).map(\.number), [4, 1])
        XCTAssertEqual(snap.rows(in: .today, filter: .week, now: now).map(\.number), [4, 1, 2])
        XCTAssertEqual(snap.count(in: .today, filter: .all, now: now), 4)
        XCTAssertEqual(snap.count(in: .auto, filter: .day, now: now), 1)
        XCTAssertEqual(TimeFilter.week.next, .all)
    }

    func testSocketPathFollowsXdgStateHome() {
        XCTAssertEqual(daemonSocketPath(environment: ["XDG_STATE_HOME": "/s"], home: "/h"),
                       "/s/gh-review-watcher/daemon.sock")
        XCTAssertEqual(daemonSocketPath(environment: [:], home: "/h"),
                       "/h/.local/state/gh-review-watcher/daemon.sock")
    }

    func testParsesBothTimeFormats() {
        let a = parseTime("2026-12-20T09:10:11Z")
        let b = parseTime("2026-12-20T09:10:11.123456789+00:00")
        XCTAssertNotNil(a)
        XCTAssertEqual(a, b)
        XCTAssertNil(parseTime("nope"))
    }

    func testNotifiesOnlyWhenItIsMyTurn() {
        let mine = Pr(repo: "o/r", number: 1, title: "t", url: "u", kind: "mine",
                      status: "ci_failed", statusLabel: "CI 失敗", needsMe: true)
        XCTAssertEqual(notice(for: .statusChanged(pr: mine, from: "waiting_review", to: "ci_failed")),
                       Notice(title: "CI 失敗: o/r#1", body: "自分の PR · t", url: "u"))
        var waiting = mine
        waiting.needsMe = false
        XCTAssertNil(notice(for: .statusChanged(pr: waiting, from: nil, to: "waiting_review")))
        XCTAssertNil(notice(for: .removed(mine)))
        XCTAssertNotNil(notice(for: .newPr(mine)))
    }

    func testReviewByIsThirtyDaysLater() {
        var c = DateComponents()
        c.year = 2026; c.month = 12; c.day = 20; c.hour = 12
        let d = Calendar(identifier: .gregorian).date(from: c)!
        XCTAssertEqual(reviewByDate(from: d), "2027-01-19")
    }
}
