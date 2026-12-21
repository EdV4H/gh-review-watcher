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
        XCTAssertEqual(full.verdict?.recommend, "request_changes")
        let assigned = snap.prs[1]
        XCTAssertEqual(assigned.kind, "assigned")
        XCTAssertNil(assigned.status)
        XCTAssertNil(assigned.rule)
        XCTAssertNil(assigned.verdict)
        XCTAssertEqual(assigned.title, "日本語のタイトル")
        XCTAssertEqual(snap.autoActions.first?.action, "approve")
        XCTAssertEqual(snap.actions, ["Open in browser"])
        XCTAssertTrue(snap.hasOnSelect)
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
}
