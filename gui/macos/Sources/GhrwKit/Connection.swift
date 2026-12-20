import Darwin
import Foundation

public enum ConnectionError: Error, CustomStringConvertible {
    case pathTooLong(String)
    case system(String, Int32)

    public var description: String {
        switch self {
        case .pathTooLong(let p): return "socket path too long: \(p)"
        case let .system(what, code): return "\(what): \(String(cString: strerror(code)))"
        }
    }
}

/// One connection to the daemon's Unix socket. Messages and the close are
/// delivered on `queue`.
public final class DaemonConnection {
    private let fd: Int32
    private let queue: DispatchQueue
    private var source: DispatchSourceRead?
    private var buffer = LineBuffer()
    private var closed = false

    public var onMessage: ((ServerMsg) -> Void)?
    /// Called once, when the daemon goes away or `close()` is called.
    public var onClose: (() -> Void)?

    /// Connect to the socket at `path`.
    public convenience init(path: String, queue: DispatchQueue = .main) throws {
        let fd = socket(AF_UNIX, Int32(SOCK_STREAM), 0)
        guard fd >= 0 else { throw ConnectionError.system("socket", errno) }
        var addr = sockaddr_un()
        addr.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else {
            Darwin.close(fd)
            throw ConnectionError.pathTooLong(path)
        }
        withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: bytes) }
        let len = socklen_t(MemoryLayout<sockaddr_un>.size)
        let rc = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, len) }
        }
        guard rc == 0 else {
            let err = errno
            Darwin.close(fd)
            throw ConnectionError.system("connect \(path)", err)
        }
        self.init(fileDescriptor: fd, queue: queue)
    }

    /// Wrap an already connected stream socket (tests use a socketpair).
    /// The connection owns `fd` from now on.
    public init(fileDescriptor fd: Int32, queue: DispatchQueue = .main) {
        self.fd = fd
        self.queue = queue
        var one: Int32 = 1
        // A write to a closed daemon must fail with EPIPE, not kill the app.
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
    }

    /// Start reading. Call after setting the handlers.
    public func start() {
        let src = DispatchSource.makeReadSource(fileDescriptor: fd, queue: queue)
        src.setEventHandler { [weak self] in self?.readAvailable() }
        src.setCancelHandler { [fd] in Darwin.close(fd) }
        source = src
        src.resume()
    }

    private func readAvailable() {
        var chunk = [UInt8](repeating: 0, count: 64 * 1024)
        let n = chunk.withUnsafeMutableBytes { read(fd, $0.baseAddress, $0.count) }
        if n <= 0 {
            if n < 0 && (errno == EAGAIN || errno == EINTR) { return }
            close()
            return
        }
        for line in buffer.append(Data(chunk[0..<n])) {
            // A line this client cannot read is skipped, not fatal.
            if let msg = try? ServerMsg.decode(line: line) {
                onMessage?(msg)
            }
        }
    }

    /// Send one request. Returns false when the daemon is gone.
    @discardableResult
    public func send(_ msg: ClientMsg) -> Bool {
        guard !closed, let data = try? msg.line() else { return false }
        var sent = 0
        while sent < data.count {
            let n = data.withUnsafeBytes { write(fd, $0.baseAddress! + sent, data.count - sent) }
            if n < 0 {
                if errno == EINTR { continue }
                return false
            }
            sent += n
        }
        return true
    }

    public func close() {
        guard !closed else { return }
        closed = true
        if let source {
            source.cancel()
        } else {
            Darwin.close(fd)
        }
        onClose?()
    }

    deinit {
        if !closed {
            closed = true
            if let source { source.cancel() } else { Darwin.close(fd) }
        }
    }
}
