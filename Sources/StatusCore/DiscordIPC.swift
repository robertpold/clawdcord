import Foundation

public enum IPCOp: UInt32 {
    case handshake = 0
    case frame = 1
    case close = 2
    case ping = 3
    case pong = 4
}

public struct IPCFrame: Equatable {
    public static let headerSize = 8
    public static let maxPayload = 1 << 20

    public let op: UInt32
    public let payload: Data

    public static func encode(op: UInt32, payload: Data) -> Data {
        var data = Data(capacity: headerSize + payload.count)
        for value in [op, UInt32(payload.count)] {
            withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) }
        }
        data.append(payload)
        return data
    }

    public static func encode(op: IPCOp, json: [String: Any]) -> Data? {
        guard let payload = try? JSONSerialization.data(withJSONObject: json) else { return nil }
        return encode(op: op.rawValue, payload: payload)
    }

    public static func decode(_ buffer: inout Data) -> [IPCFrame]? {
        var frames: [IPCFrame] = []
        while buffer.count >= headerSize {
            let header = [UInt8](buffer.prefix(headerSize))
            let op = littleEndian(header, at: 0)
            let length = Int(littleEndian(header, at: 4))
            guard length <= maxPayload else { return nil }
            guard buffer.count >= headerSize + length else { break }
            frames.append(IPCFrame(op: op, payload: Data(buffer.dropFirst(headerSize).prefix(length))))
            buffer = Data(buffer.dropFirst(headerSize + length))
        }
        return frames
    }

    static func littleEndian(_ bytes: [UInt8], at index: Int) -> UInt32 {
        (0..<4).reduce(UInt32(0)) { value, shift in value | UInt32(bytes[index + shift]) << (8 * UInt32(shift)) }
    }
}

public final class DiscordClient {
    static let socketCount = 10
    static let socketPrefix = "discord-ipc-"
    static let rpcVersion = 1
    static let readSize = 65536
    static let refusedRetry: TimeInterval = 60
    static let missingRetry: TimeInterval = 5
    static let sendTimeoutSeconds = 2
    static let readyEvent = "READY"
    static let errorEvent = "ERROR"
    static let setActivityCommand = "SET_ACTIVITY"

    let clientId: String
    let queue: DispatchQueue
    let directory: String?
    let log: (String) -> Void
    public var onStateChange: (() -> Void)?
    public var onSocketGone: (() -> Void)?
    public private(set) var isReady = false

    private var fd: Int32 = -1
    private var readSource: DispatchSourceRead?
    private var directorySource: DispatchSourceFileSystemObject?
    private var buffer = Data()
    private var retryAfter = Date.distantPast
    private var retryScheduled = false

    public init(clientId: String, queue: DispatchQueue = .main, directory: String? = DiscordClient.socketDirectory(),
                log: @escaping (String) -> Void) {
        self.clientId = clientId
        self.queue = queue
        self.directory = directory
        self.log = log
    }

    public static func socketDirectory() -> String? {
        let length = confstr(_CS_DARWIN_USER_TEMP_DIR, nil, 0)
        guard length > 0 else { return nil }
        var raw = [CChar](repeating: 0, count: length)
        guard confstr(_CS_DARWIN_USER_TEMP_DIR, &raw, length) > 0 else { return nil }
        return String(cString: raw)
    }

    public static func socketPaths(in directory: String) -> [String] {
        (0..<socketCount).map { (directory as NSString).appendingPathComponent(socketPrefix + String($0)) }
    }

    public func start() {
        watchDirectory()
        tryConnect()
    }

    private func watchDirectory() {
        guard directorySource == nil else { return }
        guard let directory else {
            log("discord: no temp directory")
            return
        }
        let directoryFd = open(directory, O_EVTONLY)
        guard directoryFd >= 0 else {
            log("discord: cannot watch temp directory")
            return
        }
        let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: directoryFd, eventMask: .write, queue: queue)
        source.setEventHandler { [weak self] in self?.tryConnect() }
        source.setCancelHandler { Darwin.close(directoryFd) }
        source.resume()
        directorySource = source
    }

    public func tryConnect() {
        guard fd < 0, let directory else { return }
        guard Date() >= retryAfter else {
            scheduleRetry()
            return
        }
        var found = false
        for path in DiscordClient.socketPaths(in: directory) {
            var info = stat()
            guard stat(path, &info) == 0, (info.st_mode & S_IFMT) == S_IFSOCK else { continue }
            found = true
            let socketFd = DiscordClient.openSocket(path)
            guard socketFd >= 0 else { continue }
            attach(socketFd)
            send(op: .handshake, json: ["v": DiscordClient.rpcVersion, "client_id": clientId])
            return
        }
        retryAfter = Date().addingTimeInterval(DiscordClient.missingRetry)
        if found { scheduleRetry() } else { onSocketGone?() }
    }

    public func setActivity(_ activity: [String: Any]?) {
        guard isReady else { return }
        var args: [String: Any] = ["pid": Int(getpid())]
        if let activity { args["activity"] = activity }
        send(op: .frame, json: ["cmd": DiscordClient.setActivityCommand, "args": args, "nonce": UUID().uuidString])
    }

    static func openSocket(_ path: String) -> Int32 {
        let socketFd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard socketFd >= 0 else { return -1 }
        var on: Int32 = 1
        setsockopt(socketFd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        var timeout = timeval(tv_sec: sendTimeoutSeconds, tv_usec: 0)
        setsockopt(socketFd, SOL_SOCKET, SO_SNDTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else {
            Darwin.close(socketFd)
            return -1
        }
        withUnsafeMutableBytes(of: &address.sun_path) { raw in
            raw.copyBytes(from: bytes)
            raw[bytes.count] = 0
        }
        let result = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(socketFd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard result == 0 else {
            Darwin.close(socketFd)
            return -1
        }
        return socketFd
    }

    private func attach(_ socketFd: Int32) {
        directorySource?.cancel()
        directorySource = nil
        fd = socketFd
        buffer = Data()
        let source = DispatchSource.makeReadSource(fileDescriptor: socketFd, queue: queue)
        source.setEventHandler { [weak self] in self?.readAvailable() }
        source.setCancelHandler { Darwin.close(socketFd) }
        source.resume()
        readSource = source
    }

    private func readAvailable() {
        var chunk = [UInt8](repeating: 0, count: DiscordClient.readSize)
        let count = Darwin.read(fd, &chunk, chunk.count)
        guard count > 0 else {
            disconnect(reason: "discord: connection closed", retry: DiscordClient.missingRetry)
            return
        }
        buffer.append(contentsOf: chunk[0..<count])
        guard let frames = IPCFrame.decode(&buffer) else {
            disconnect(reason: "discord: bad frame", retry: DiscordClient.refusedRetry)
            return
        }
        for frame in frames where fd >= 0 { handle(frame) }
    }

    private func handle(_ frame: IPCFrame) {
        let json = (try? JSONSerialization.jsonObject(with: frame.payload)) as? [String: Any] ?? [:]
        switch IPCOp(rawValue: frame.op) {
        case .frame?:
            let event = json["evt"] as? String
            if event == DiscordClient.readyEvent {
                isReady = true
                log("discord: ready")
                onStateChange?()
            } else if event == DiscordClient.errorEvent {
                let data = json["data"] as? [String: Any]
                log("discord: error \(data?["message"] as? String ?? "")")
            } else if json["cmd"] as? String == DiscordClient.setActivityCommand {
                log("discord: activity accepted")
            }
        case .ping?:
            write(IPCFrame.encode(op: IPCOp.pong.rawValue, payload: frame.payload))
        case .close?:
            disconnect(reason: "discord: refused \(json["message"] as? String ?? "")", retry: DiscordClient.refusedRetry)
        default:
            break
        }
    }

    private func send(op: IPCOp, json: [String: Any]) {
        guard let data = IPCFrame.encode(op: op, json: json) else { return }
        write(data)
    }

    private func write(_ data: Data) {
        guard fd >= 0 else { return }
        let socketFd = fd
        let delivered = data.withUnsafeBytes { raw -> Bool in
            guard let base = raw.baseAddress else { return true }
            var sent = 0
            while sent < raw.count {
                let written = Darwin.write(socketFd, base + sent, raw.count - sent)
                if written < 0 && errno == EINTR { continue }
                guard written > 0 else { return false }
                sent += written
            }
            return true
        }
        if !delivered { disconnect(reason: "discord: write failed", retry: DiscordClient.missingRetry) }
    }

    private func disconnect(reason: String, retry: TimeInterval) {
        log(reason)
        readSource?.cancel()
        readSource = nil
        fd = -1
        buffer = Data()
        let wasReady = isReady
        isReady = false
        retryAfter = Date().addingTimeInterval(retry)
        watchDirectory()
        if retry > 0 { scheduleRetry() }
        if wasReady { onStateChange?() }
    }

    private func scheduleRetry() {
        guard !retryScheduled else { return }
        retryScheduled = true
        queue.asyncAfter(deadline: .now() + max(retryAfter.timeIntervalSinceNow, 0)) { [weak self] in
            self?.retryScheduled = false
            self?.tryConnect()
        }
    }
}
