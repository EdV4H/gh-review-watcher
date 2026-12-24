import Foundation
import XCTest

@testable import GhrwKit

/// `crates/ghrw-proto/fixtures`, written by the Rust tests.
private let fixtures = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent()  // GhrwKitTests
    .deletingLastPathComponent()  // Tests
    .deletingLastPathComponent()  // macos
    .deletingLastPathComponent()  // gui
    .deletingLastPathComponent()  // repo root
    .appendingPathComponent("crates/ghrw-proto/fixtures")

private func fixtureLines(_ name: String) throws -> [Data] {
    var buf = LineBuffer()
    return buf.append(try Data(contentsOf: fixtures.appendingPathComponent(name)))
}

private func json(_ data: Data) throws -> NSObject {
    try JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed]) as! NSObject
}

final class ProtocolTests: XCTestCase {
    func testDecodesEveryServerMessageTheDaemonWrites() throws {
        let msgs = try fixtureLines("server.jsonl").map(ServerMsg.decode(line:))
        XCTAssertEqual(msgs.count, 8)

        XCTAssertEqual(msgs[0], .hello(version: protocolVersion, pid: 4242))

        guard case .snapshot(let snap) = msgs[1] else { return XCTFail("\(msgs[1])") }
        XCTAssertEqual(snap.prs.count, 2)
        let full = snap.prs[0]
        XCTAssertEqual(full.id, "acme/api#42")
        XCTAssertEqual(full.title, "Fix the \"login\" flow\nand more")
        XCTAssertEqual(full.status, "decide")
        XCTAssertTrue(full.needsMe)
        XCTAssertEqual(full.policy, "comment_only")
        XCTAssertEqual(full.rule, RuleRef(id: "author-alice", guard_: false, expired: true))
        XCTAssertEqual(full.verdict?.must, 1)
        XCTAssertEqual(full.about, About(body: "## 背景\n\n- [x] 直した", base: "main", head: "fix/login",
                                         additions: 120, deletions: 30, changedFiles: 2,
                                         files: ["src/a.rs", "src/b.rs"]))
        XCTAssertNil(snap.prs[1].about)
        XCTAssertEqual(full.verdict?.recommend, "request_changes")
        XCTAssertEqual(full.verdict?.summary, "要修正 1 件です。")
        XCTAssertEqual(full.verdict?.findings, [Finding(
            severity: "must", title: "Null check", path: "src/a.rs", lineStart: 10, lineEnd: 12,
            problem: "p", impact: "i", suggestion: "s")])
        XCTAssertEqual(full.actions, ["Approve", "まとめコメント"])
        XCTAssertEqual(full.recommendedAction, "まとめコメント")
        XCTAssertEqual(full.summaryAction, "まとめを作る")
        XCTAssertEqual(full.autoMerge, "SQUASH")
        XCTAssertEqual(full.running, ["Approve"])
        XCTAssertTrue(full.isRunning)
        XCTAssertFalse(full.summaryIsStale)
        let assigned = snap.prs[1]
        XCTAssertEqual(assigned.kind, "assigned")
        XCTAssertNil(assigned.status)
        XCTAssertNil(assigned.rule)
        XCTAssertNil(assigned.verdict)
        XCTAssertEqual(assigned.actions, [])
        XCTAssertNil(assigned.recommendedAction)
        XCTAssertNil(assigned.autoMerge)
        XCTAssertEqual(assigned.running, [])
        XCTAssertEqual(assigned.title, "日本語のタイトル")
        XCTAssertEqual(snap.autoActions.first?.action, "approve")
        XCTAssertEqual(snap.actions, ["Open in browser"])
        XCTAssertTrue(snap.hasOnSelect)
        XCTAssertTrue(snap.hasSubmitReview)
        XCTAssertEqual(snap.interval, 120)
        XCTAssertEqual(snap.warnings.count, 1)
        XCTAssertNotNil(parseTime(snap.polledAt))

        XCTAssertEqual(msgs[2], .event(.newPr(full)))
        XCTAssertEqual(msgs[3], .event(.removed(assigned)))
        XCTAssertEqual(msgs[4], .event(.statusChanged(pr: full, from: nil, to: "decide")))
        guard case .event(.autoAction(let a)) = msgs[5] else { return XCTFail("\(msgs[5])") }
        XCTAssertEqual(a.rule, "repo-acme-api")
        XCTAssertEqual(msgs[6], .pollError("gh: HTTP 502"))
        XCTAssertEqual(msgs[7], .ack(ok: false, message: "no action named 'nope'"))
    }

    func testEncodesClientMessagesLikeTheRustSide() throws {
        let expected = try fixtureLines("client.jsonl")
        let ours: [ClientMsg] = [
            .refresh,
            .runAction(repo: "acme/api", number: 42, action: "Open in browser"),
            .addRule(target: .author("alice"), policy: "comment_only", reviewBy: "2027-01-19"),
            .select(repo: "acme/api", number: 42),
            .addRule(target: .label("yolo"), policy: "ask", reviewBy: nil),
            .submitReview(repo: "acme/api", number: 42, review: ReviewDraft(
                sha: "abc123", event: "REQUEST_CHANGES", body: "要修正 1 件です。",
                comments: [
                    InlineComment(path: "src/a.rs", lineStart: 10, lineEnd: 12, body: "Null check"),
                    InlineComment(path: "src/b.rs", lineStart: 3, body: "命名"),
                ])),
        ]
        XCTAssertEqual(ours.count, expected.count)
        for (msg, want) in zip(ours, expected) {
            let line = try msg.line()
            XCTAssertEqual(line.last, 0x0A)
            XCTAssertEqual(try json(line.dropLast()), try json(want), "\(msg)")
        }
    }

    func testSnapshotFromAnOlderDaemonHasNoOnSelect() throws {
        let line = #"{"type":"snapshot","prs":[],"warnings":[],"auto_actions":[],"polled_at":"","actions":[]}"#
        XCTAssertEqual(try ServerMsg.decode(line: Data(line.utf8)), .snapshot(Snapshot()))
    }

    func testUnknownTypesDoNotFail() throws {
        let msg = try ServerMsg.decode(line: Data(#"{"type":"future","x":1}"#.utf8))
        XCTAssertEqual(msg, .unknown("future"))
        let ev = try ServerMsg.decode(line: Data(#"{"type":"event","event":{"kind":"later"}}"#.utf8))
        XCTAssertEqual(ev, .event(.unknown("later")))
    }

    func testLineBufferJoinsSplitWrites() {
        var buf = LineBuffer()
        XCTAssertEqual(buf.append(Data("{\"a\":".utf8)), [])
        let lines = buf.append(Data("1}\n\n{\"b\":2}\n{\"c\"".utf8))
        XCTAssertEqual(lines.map { String(decoding: $0, as: UTF8.self) }, [#"{"a":1}"#, #"{"b":2}"#])
        XCTAssertEqual(buf.append(Data(":3}\n".utf8)).count, 1)
    }

    func testOlderDaemonsWithoutSummariesStillDecode() throws {
        let line = #"{"type":"snapshot","prs":[{"repo":"a/b","number":1,"title":"t","author":"x","url":"u","updated_at":"","labels":[],"kind":"review","status":"decide","status_label":null,"needs_me":true,"review_requested":true,"assigned":false,"head_sha":"s","policy":null,"policy_label":null,"rule":null,"verdict":{"state":"done","reviewed_sha":"s","must":0,"want":1,"nit":0,"recommend":null,"report":null}}],"warnings":[],"auto_actions":[],"polled_at":"","actions":[]}"#
        guard case .snapshot(let snap) = try ServerMsg.decode(line: Data(line.utf8)) else {
            return XCTFail("not a snapshot")
        }
        XCTAssertEqual(snap.prs[0].actions, [])
        XCTAssertNil(snap.prs[0].recommendedAction)
        XCTAssertNil(snap.prs[0].autoMerge)
        XCTAssertFalse(snap.prs[0].isRunning)
        XCTAssertNil(snap.prs[0].verdict?.summary)
        XCTAssertEqual(snap.prs[0].verdict?.findings, [])
        XCTAssertEqual(snap.prs[0].verdict?.hasSummary, true)
    }

    func testFindingLinksPointAtTheReviewedCommit() {
        let f = Finding(severity: "want", title: "t", path: "src/a.rs", lineStart: 10, lineEnd: 12)
        XCTAssertEqual(f.permalink(repo: "acme/api", sha: "abc")?.absoluteString,
                       "https://github.com/acme/api/blob/abc/src/a.rs#L10-L12")
        XCTAssertEqual(f.location, "src/a.rs:10-12")
        let one = Finding(severity: "nit", path: "b.rs", lineStart: 3)
        XCTAssertEqual(one.permalink(repo: "acme/api", sha: "abc")?.absoluteString,
                       "https://github.com/acme/api/blob/abc/b.rs#L3")
        XCTAssertEqual(one.location, "b.rs:3")
        XCTAssertNil(Finding(severity: "nit").permalink(repo: "acme/api", sha: "abc"))
    }

    func testToneFollowsTheWorstFinding() {
        XCTAssertEqual(Verdict(state: "done", must: 1, want: 3).tone, .caution)
        XCTAssertEqual(Verdict(state: "done", want: 1, nit: 2).tone, .warning)
        XCTAssertEqual(Verdict(state: "done", nit: 2).tone, .note)
        XCTAssertFalse(Verdict(state: "reviewing").hasSummary)
        XCTAssertTrue(Verdict(state: "done", summary: "ok").hasSummary)
    }

    func testSummaryIsStaleAfterAPush() {
        var pr = Pr(repo: "a/b", number: 1, headSha: "new",
                    verdict: Verdict(state: "done", reviewedSha: "old"))
        XCTAssertTrue(pr.summaryIsStale)
        pr.headSha = "old"
        XCTAssertFalse(pr.summaryIsStale)
    }

    func testInlineDraftStartsFromTheFindings() {
        let findings = [
            Finding(severity: "must", title: "Null", path: "a.rs", lineStart: 10, lineEnd: 12,
                    problem: "p", impact: "i", suggestion: "s"),
            Finding(severity: "nit", title: "Name", path: "b.rs", lineStart: 3),
            Finding(severity: "want", title: "No path"),
        ]
        var d = InlineDraft(verdict: Verdict(state: "done", reviewedSha: "abc", must: 1, nit: 1,
                                             summary: "s1", findings: findings))
        XCTAssertEqual(d.picked, [true, false, true])
        XCTAssertEqual(d.event, "REQUEST_CHANGES")
        XCTAssertEqual(d.body, "s1")
        XCTAssertEqual(d.bodies[0], """
            ![must](https://img.shields.io/badge/review-must-red.svg) **Null**
            - **問題**: p
            - **影響**: i
            - **提案**: s
            """)
        // A finding without a place is left out of the inline comments.
        var r = d.review(findings: findings)
        XCTAssertEqual(r.sha, "abc")
        XCTAssertEqual(r.comments.map(\.path), ["a.rs"])
        XCTAssertEqual(r.comments[0].lineEnd, 12)
        XCTAssertTrue(d.canSend(findings: findings))

        d.picked = [false, true, false]
        d.bodies[1] = "edited"
        r = d.review(findings: findings)
        XCTAssertEqual(r.comments, [InlineComment(path: "b.rs", lineStart: 3, body: "edited")])

        d.bodies[1] = "  "
        XCTAssertFalse(d.canSend(findings: findings))
        d.picked = [false, false, false]
        d.body = ""
        XCTAssertFalse(d.canSend(findings: findings))
        d.event = "APPROVE"
        XCTAssertTrue(d.canSend(findings: findings))
    }
}
