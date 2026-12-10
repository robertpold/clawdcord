import Foundation

public enum LineReader {
    public static let chunkSize = 256 << 10
    static let minimumCapacity = 4 << 10
    static let newline: Int32 = 0x0A

    public static func read(path: String, from offset: UInt64, line handler: (UnsafeRawBufferPointer) -> Void) -> UInt64? {
        let fd = open(path, O_RDONLY | O_CLOEXEC)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var info = stat()
        guard fstat(fd, &info) == 0 else { return nil }
        let size = UInt64(max(info.st_size, 0))
        let start = offset > size ? 0 : offset
        let remaining = size - start
        var capacity = Int(min(UInt64(chunkSize), max(remaining, UInt64(minimumCapacity))))
        var buffer = UnsafeMutableRawPointer.allocate(byteCount: capacity, alignment: 1)
        defer { buffer.deallocate() }
        var filled = 0
        var consumed = start
        var position = off_t(start)
        while true {
            if filled == capacity {
                let grown = UnsafeMutableRawPointer.allocate(byteCount: capacity * 2, alignment: 1)
                grown.copyMemory(from: buffer, byteCount: filled)
                buffer.deallocate()
                buffer = grown
                capacity *= 2
            }
            let count = pread(fd, buffer + filled, capacity - filled, position)
            if count < 0, errno == EINTR { continue }
            guard count > 0 else { break }
            position += off_t(count)
            filled += count
            var lineStart = 0
            while lineStart < filled, let hit = memchr(buffer + lineStart, newline, filled - lineStart) {
                let end = buffer.distance(to: hit)
                if end > lineStart { handler(UnsafeRawBufferPointer(start: buffer + lineStart, count: end - lineStart)) }
                lineStart = end + 1
            }
            guard lineStart > 0 else { continue }
            consumed += UInt64(lineStart)
            filled -= lineStart
            if filled > 0 { memmove(buffer, buffer + lineStart, filled) }
        }
        return consumed
    }
}
