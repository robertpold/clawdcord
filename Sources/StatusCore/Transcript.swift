import Foundation

public enum Activity: Codable, Equatable {
    case tool(String)
    case thinking
    case waiting
}

public struct LineEvent: Equatable {
    public var date: Date
    public var cwd: String?
    public var sidechain: Bool
    public var model: String?
    public var messageId: String?
    public var tokens: Int
    public var activity: Activity?
}

struct RawLine: Decodable {
    let type: String?
    let timestamp: String?
    let cwd: String?
    let isSidechain: Bool?
    let isMeta: Bool?
    let message: RawMessage?
}

struct RawMessage: Decodable {
    let id: String?
    let model: String?
    let stopReason: String?
    let usage: RawUsage?
    let content: RawContent?

    enum CodingKeys: String, CodingKey {
        case id, model, usage, content
        case stopReason = "stop_reason"
    }
}

struct RawUsage: Decodable {
    let input: Int?
    let cacheCreation: Int?
    let cacheRead: Int?
    let output: Int?

    enum CodingKeys: String, CodingKey {
        case input = "input_tokens"
        case cacheCreation = "cache_creation_input_tokens"
        case cacheRead = "cache_read_input_tokens"
        case output = "output_tokens"
    }

    var total: Int { (input ?? 0) + (cacheCreation ?? 0) + (cacheRead ?? 0) + (output ?? 0) }
}

enum RawContent: Decodable {
    case text(String)
    case blocks([RawBlock])

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let text = try? container.decode(String.self) {
            self = .text(text)
        } else {
            self = .blocks((try? container.decode([RawBlock].self)) ?? [])
        }
    }
}

struct RawBlock: Decodable {
    let type: String?
    let name: String?
    let text: String?
}

public enum Transcript {
    static let assistantMarker = Array(#""type":"assistant""#.utf8)
    static let userMarker = Array(#""type":"user""#.utf8)
    static let assistantType = "assistant"
    static let userType = "user"
    static let syntheticModel = "<synthetic>"
    static let claudePrefix = "claude-"
    static let dateSuffixLength = 8
    static let toolUseBlock = "tool_use"
    static let toolResultBlock = "tool_result"
    static let toolUseStop = "tool_use"
    static let waitingPrefixes = ["[Request interrupted", "<command-", "<local-command"]
    static let tmYearBase = 1900
    static let decoder = JSONDecoder()
    static let isoFractional: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()
    static let isoPlain = ISO8601DateFormatter()

    public static func parse(_ bytes: UnsafeRawBufferPointer) -> LineEvent? {
        guard let base = bytes.baseAddress, contains(bytes, assistantMarker) || contains(bytes, userMarker) else { return nil }
        return parse(Data(bytesNoCopy: UnsafeMutableRawPointer(mutating: base), count: bytes.count, deallocator: .none))
    }

    public static func parse(_ data: Data) -> LineEvent? {
        guard let raw = try? decoder.decode(RawLine.self, from: data),
              let stamp = raw.timestamp, let date = parseTimestamp(stamp),
              let message = raw.message else { return nil }
        var event = LineEvent(date: date, cwd: raw.cwd, sidechain: raw.isSidechain ?? false,
                              model: nil, messageId: nil, tokens: 0, activity: nil)
        switch raw.type {
        case assistantType?:
            event.messageId = message.id
            event.tokens = message.usage?.total ?? 0
            if let model = message.model, model != syntheticModel { event.model = model }
            event.activity = assistantActivity(message)
        case userType?:
            if raw.isMeta != true { event.activity = userActivity(message.content) }
        default:
            return nil
        }
        return event
    }

    static func assistantActivity(_ message: RawMessage) -> Activity {
        if case .blocks(let blocks)? = message.content,
           let tool = blocks.last(where: { $0.type == toolUseBlock })?.name {
            return .tool(tool)
        }
        switch message.stopReason {
        case nil, toolUseStop?: return .thinking
        default: return .waiting
        }
    }

    static func userActivity(_ content: RawContent?) -> Activity {
        let texts: [String]
        switch content {
        case .text(let text)?:
            texts = [text]
        case .blocks(let blocks)?:
            if blocks.contains(where: { $0.type == toolResultBlock }) { return .thinking }
            texts = blocks.compactMap(\.text)
        case nil:
            texts = []
        }
        let waiting = texts.contains { text in waitingPrefixes.contains { text.hasPrefix($0) } }
        return waiting ? .waiting : .thinking
    }

    static func contains(_ haystack: UnsafeRawBufferPointer, _ needle: [UInt8]) -> Bool {
        guard let base = haystack.baseAddress, haystack.count >= needle.count else { return false }
        return needle.withUnsafeBytes { memmem(base, haystack.count, $0.baseAddress, needle.count) != nil }
    }

    public static func parseTimestamp(_ text: String) -> Date? {
        let u = Array(text.utf8)
        guard u.count >= 20, u[4] == UInt8(ascii: "-"), u[7] == UInt8(ascii: "-"), u[10] == UInt8(ascii: "T"),
              u[13] == UInt8(ascii: ":"), u[16] == UInt8(ascii: ":"), u[u.count - 1] == UInt8(ascii: "Z") else {
            return isoFractional.date(from: text) ?? isoPlain.date(from: text)
        }
        func number(_ range: Range<Int>) -> Int? {
            var value = 0
            for index in range {
                let digit = Int(u[index]) - Int(UInt8(ascii: "0"))
                guard (0...9).contains(digit) else { return nil }
                value = value * 10 + digit
            }
            return value
        }
        guard let year = number(0..<4), let month = number(5..<7), let day = number(8..<10),
              let hour = number(11..<13), let minute = number(14..<16), let second = number(17..<19) else { return nil }
        var fraction = 0.0
        if u[19] == UInt8(ascii: ".") {
            guard let digits = number(20..<(u.count - 1)) else { return nil }
            fraction = Double(digits) / pow(10, Double(u.count - 21))
        } else if u.count != 20 {
            return nil
        }
        var parts = tm()
        parts.tm_year = Int32(year - tmYearBase)
        parts.tm_mon = Int32(month - 1)
        parts.tm_mday = Int32(day)
        parts.tm_hour = Int32(hour)
        parts.tm_min = Int32(minute)
        parts.tm_sec = Int32(second)
        return Date(timeIntervalSince1970: Double(timegm(&parts)) + fraction)
    }

    public static func displayModel(_ id: String?) -> String? {
        guard var name = id?.lowercased() else { return nil }
        if let bracket = name.firstIndex(of: "[") { name = String(name[..<bracket]) }
        guard name.hasPrefix(claudePrefix) else { return nil }
        var parts = name.dropFirst(claudePrefix.count).split(separator: "-").map(String.init)
        if let last = parts.last, last.count == dateSuffixLength, last.allSatisfy(\.isNumber) { parts.removeLast() }
        guard let family = parts.first(where: { $0.allSatisfy(\.isLetter) }) else { return nil }
        let version = parts.filter { $0.allSatisfy(\.isNumber) }
        guard !version.isEmpty else { return nil }
        return family.prefix(1).uppercased() + family.dropFirst() + " " + version.joined(separator: ".")
    }
}
