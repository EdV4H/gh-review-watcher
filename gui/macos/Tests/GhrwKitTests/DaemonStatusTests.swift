import Foundation
import XCTest

@testable import GhrwKit

final class DaemonStatusTests: XCTestCase {
    private let now = parseTime("2026-12-24T06:00:00Z")!

    private func ago(_ minutes: Double) -> Date { now.addingTimeInterval(-minutes * 60) }

    func testConnectedWhilePollsKeepComing() {
        var f = DaemonFacts(link: .connected, service: .on, polledAt: ago(2), connectedAt: ago(60), interval: 120)
        XCTAssertEqual(f.state(now: now), .connected)
        f.pollFailed = true
        XCTAssertEqual(f.state(now: now), .fetchFailing)
    }

    func testAConnectedDaemonThatStoppedPollingIsStalled() {
        // Seen in real use: alive and connected, but the last poll was a day ago.
        var f = DaemonFacts(link: .connected, service: .on, polledAt: ago(29 * 60), connectedAt: ago(1), interval: 120)
        XCTAssertEqual(f.state(now: now), .stalled)
        XCTAssertTrue(f.canRestart)
        // A long interval is not a stall.
        f.polledAt = ago(20)
        f.interval = 1800
        XCTAssertEqual(f.state(now: now), .connected)
        // Nor is a poll missed while the Mac slept.
        f.interval = 120
        XCTAssertEqual(f.state(now: now), .stalled)
        f.wokeAt = ago(1)
        XCTAssertEqual(f.state(now: now), .connected)
    }

    func testTheFirstPollHasTimeToFinish() {
        var f = DaemonFacts(link: .connected, connectedAt: ago(3))
        XCTAssertEqual(f.state(now: now), .connected)
        f.connectedAt = ago(10)
        XCTAssertEqual(f.state(now: now), .stalled)
    }

    func testDownTellsStoppedFromDisconnected() {
        XCTAssertEqual(DaemonFacts(link: .down, service: .on).state(now: now), .disconnected)
        XCTAssertEqual(DaemonFacts(link: .down, service: .notBundled).state(now: now), .disconnected)
        XCTAssertEqual(DaemonFacts(link: .down, service: .off).state(now: now), .stopped)
        XCTAssertEqual(DaemonFacts(link: .down, service: .needsApproval).state(now: now), .needsApproval)
        XCTAssertEqual(DaemonFacts(link: .down, service: .on, busy: .restarting).state(now: now), .restarting)
    }

    func testControls() {
        let off = DaemonFacts(link: .down, service: .off)
        XCTAssertTrue(off.canStart)
        XCTAssertFalse(off.canRestart || off.canStop)

        let own = DaemonFacts(link: .connected, service: .on, ownedByApp: true)
        XCTAssertTrue(own.canRestart && own.canStop)
        XCTAssertFalse(own.canStart || own.isForeign)

        // Someone else's daemon is left alone, and ours cannot start beside it.
        let foreign = DaemonFacts(link: .connected, service: .off, ownedByApp: false)
        XCTAssertTrue(foreign.isForeign)
        XCTAssertFalse(foreign.canStart || foreign.canRestart || foreign.canStop)

        // An older daemon left over from before an update can be restarted.
        XCTAssertTrue(DaemonFacts(link: .incompatible, service: .on, ownedByApp: true).canRestart)
        XCTAssertFalse(DaemonFacts(link: .down, service: .on, busy: .restarting).canRestart)
    }

    func testAppDaemonPath() {
        XCTAssertTrue(isAppDaemon(path: "/Applications/GhReviewWatcherBar.app/Contents/MacOS/gh-review-watcher"))
        XCTAssertFalse(isAppDaemon(path: "/Users/me/gh-review-watcher/target/release/gh-review-watcher"))
    }
}

final class PrCommandsTests: XCTestCase {
    private func pr(_ actions: [String], recommended: String? = nil, verdict: Verdict? = nil) -> Pr {
        Pr(repo: "o/r", number: 1, headSha: "h", verdict: verdict, actions: actions,
           recommendedAction: recommended, summaryAction: actions.first { $0 == "まとめを作る" })
    }

    func testTheRecommendedActionIsThePrimaryOne() {
        let c = PrCommands(pr(["Rebase", "まとめを作る", "Approve"], recommended: "Approve",
                              verdict: Verdict(state: "done", reviewedSha: "h")), canInline: true)
        XCTAssertEqual(c?.primary, .action("Approve"))
        XCTAssertEqual(c?.isRecommended, true)
        XCTAssertEqual(c?.others, [.action("Rebase"), .action("まとめを作る"), .inline])
    }

    func testWithoutASummaryMakingOneLeads() {
        for verdict in [nil, Verdict(state: "done", reviewedSha: "older")] {
            let c = PrCommands(pr(["Rebase", "まとめを作る"], verdict: verdict), canInline: false)
            XCTAssertEqual(c?.primary, .action("まとめを作る"))
            XCTAssertEqual(c?.isRecommended, false)
            XCTAssertEqual(c?.others, [.action("Rebase")])
        }
    }

    func testNothingObviousOnlyOpensTheMenu() {
        // Seen in real use: Rebase led only because it came first.
        let done = PrCommands(pr(["Rebase", "まとめを作る"], verdict: Verdict(state: "done", reviewedSha: "h")),
                              canInline: false)
        XCTAssertNotNil(done)
        XCTAssertNil(done?.primary)
        XCTAssertEqual(done?.others, [.action("Rebase"), .action("まとめを作る")])
        XCTAssertNil(PrCommands(pr(["Rebase"], recommended: "gone"), canInline: false)?.primary)
    }

    func testNothingToDo() {
        XCTAssertNil(PrCommands(pr([]), canInline: false))
        XCTAssertEqual(PrCommands(pr([]), canInline: true)?.others, [.inline])
    }
}
