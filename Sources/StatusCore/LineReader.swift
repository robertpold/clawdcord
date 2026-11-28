import Foundation

public enum LineReader {
    public static let chunkSize = 4 << 20
    static let newline: Int32 = 0x0A

    public static func read(path: String, from offset: UInt64, line handler: (UnsafeRawBufferPointer) -> Void) -> UInt64? {
        guard let handle = FileHandle(forReadingAtPath: path) else { return nil }
        defer { try? handle.close() }
        guard let size = try? handle.seekToEnd() else { return nil }
        let start = offset > size ? 0 : offset
        guard (try? handle.seek(toOffset: start)) != nil else { return nil }
        var pending = Data()
        var consumed = start
        var more = true
        while more {
            more = autoreleasepool { () -> Bool in
                guard let chunk = try? handle.read(upToCount: chunkSize), !chunk.isEmpty else { return false }
                pending.append(chunk)
                let used = pending.withUnsafeBytes { buffer -> Int in
                    guard let base = buffer.baseAddress else { return 0 }
                    var position = 0
                    while position < buffer.count, let hit = memchr(base + position, newline, buffer.count - position) {
                        let end = base.distance(to: UnsafeRawPointer(hit))
                        if end > position { handler(UnsafeRawBufferPointer(rebasing: buffer[position..<end])) }
                        position = end + 1
                    }
                    return position
                }
                consumed += UInt64(used)
                pending.removeSubrange(pending.startIndex..<(pending.startIndex + used))
                return true
            }
        }
        return consumed
    }
}
