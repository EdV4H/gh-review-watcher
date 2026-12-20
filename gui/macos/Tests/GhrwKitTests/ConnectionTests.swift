import Darwin
import Foundation
import XCTest

@testable import GhrwKit

private func send(_ fd: Int32, _ text: String) -> Int {
    text.withCString { write(fd, $0, strlen($0)) }
}

final class ConnectionTests: XCTestCase {
    func testReadsLinesAndSendsRequestsOverASocketPair() throws {
        var fds: [Int32] = [0, 0]
        XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &fds), 0)
        let daemonSide = fds[1]
        defer { close(daemonSide) }

        let queue = DispatchQueue(label: "test")
        let conn = DaemonConnection(fileDescriptor: fds[0], queue: queue)
        let got = expectation(description: "two messages")
        got.expectedFulfillmentCount = 2
        let closed = expectation(description: "closed")
        var msgs: [ServerMsg] = []
        conn.onMessage = { msgs.append($0); got.fulfill() }
        conn.onClose = { closed.fulfill() }
        conn.start()

        // Split across writes, with an undecodable line in between.
        let text = "{\"type\":\"hello\",\"version\":1,\"pid\":7}\nnot json\n{\"type\":\"ack\",\"ok\":true,"
        XCTAssertEqual(send(daemonSide, text), text.utf8.count)
        XCTAssertEqual(send(daemonSide, "\"message\":\"refreshing\"}\n"), 24)
        wait(for: [got], timeout: 5)
        XCTAssertEqual(msgs, [.hello(version: 1, pid: 7), .ack(ok: true, message: "refreshing")])

        XCTAssertTrue(queue.sync { conn.send(.refresh) })
        var buf = [UInt8](repeating: 0, count: 256)
        let n = read(daemonSide, &buf, buf.count)
        XCTAssertEqual(String(decoding: buf[0..<max(n, 0)], as: UTF8.self), "{\"type\":\"refresh\"}\n")

        shutdown(daemonSide, SHUT_RDWR)
        wait(for: [closed], timeout: 5)
        XCTAssertFalse(queue.sync { conn.send(.refresh) })
    }

    func testConnectingToAMissingSocketFails() {
        XCTAssertThrowsError(try DaemonConnection(path: "/nonexistent/ghrw.sock"))
        XCTAssertThrowsError(try DaemonConnection(path: "/" + String(repeating: "x", count: 200)))
    }
}
