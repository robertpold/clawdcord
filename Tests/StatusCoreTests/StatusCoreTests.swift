import Foundation
import Testing
@testable import StatusCore

enum Fixture {
    static let configURL = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("config.example.json")
    static let calendar: Calendar = {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 2 * 60 * 60)!
        return calendar
    }()
    static let now = ISO8601DateFormatter().date(from: "2026-11-26T12:00:00Z")!
    static let siteRoot = Config.expand("~/Developer/my-site")
    static let usage = ["input_tokens": 10, "cache_creation_input_tokens": 20, "cache_read_input_tokens": 30, "output_tokens": 40]
    static let russianTexts = Texts(
        title: "Claude", language: .ru,
        sessions: PluralText(one: "{n} сессия в работе", few: "{n} сессии в работе", many: "{n} сессий в работе"),
        tokens: PluralText(one: "{n} токен сегодня", few: "{n} токена сегодня", many: "{n} токенов сегодня"),
        thousand: "{n} тыс.", million: "{n} млн", billion: "{n} млрд")

    static func config() throws -> Config { try JSONDecoder().decode(Config.self, from: Data(contentsOf: configURL)) }

    static func json(_ object: [String: Any]) -> Data {
        try! JSONSerialization.data(withJSONObject: object)
    }

    static func assistant(id: String, at time: String, blocks: [[String: Any]], stop: String?,
                          cwd: String = siteRoot + "/.claude/worktrees/x", model: String = "claude-opus-5-5") -> Data {
        let message: [String: Any] = ["id": id, "model": model, "content": blocks, "usage": usage,
                                      "stop_reason": stop.map { $0 as Any } ?? NSNull()]
        return json(["type": "assistant", "timestamp": time, "cwd": cwd, "isSidechain": false, "message": message])
    }

    static func user(at time: String, content: Any, meta: Bool = false) -> Data {
        json(["type": "user", "timestamp": time, "cwd": siteRoot, "isSidechain": false, "isMeta": meta,
              "message": ["role": "user", "content": content]])
    }

    static func tempFile(_ lines: [Data], trailingNewline: Bool = true) -> String {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".jsonl")
        var data = Data()
        for (index, line) in lines.enumerated() {
            data.append(line)
            if index < lines.count - 1 || trailingNewline { data.append(0x0A) }
        }
        try! data.write(to: url)
        return url.path
    }

    static func tracker() -> Tracker {
        Tracker(state: nil, seen: [], now: now, calendar: calendar)
    }

    static func socketDirectory() throws -> String {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("cs-" + UUID().uuidString.prefix(8))
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url.path
    }

    static func staleSocket(at path: String) {
        let socketFd = socket(AF_UNIX, SOCK_STREAM, 0)
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        withUnsafeMutableBytes(of: &address.sun_path) { raw in
            raw.copyBytes(from: bytes)
            raw[bytes.count] = 0
        }
        _ = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(socketFd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        close(socketFd)
    }
}

@Test func test_displayModel_knownIds_shortNames() {
    #expect(Transcript.displayModel("claude-opus-5-5") == "Opus 5.5")
    #expect(Transcript.displayModel("claude-sonnet-4-5-20250929") == "Sonnet 4.5")
    #expect(Transcript.displayModel("claude-3-5-sonnet-20241022") == "Sonnet 3.5")
    #expect(Transcript.displayModel("claude-opus-4-6[1m]") == "Opus 4.6")
    #expect(Transcript.displayModel("claude-fable-5-2") == "Fable 5.2")
}

@Test func test_displayModel_badInput_nil() {
    #expect(Transcript.displayModel("<synthetic>") == nil)
    #expect(Transcript.displayModel(nil) == nil)
    #expect(Transcript.displayModel("claude-") == nil)
}

@Test func test_parseTimestamp_formats_exactDates() {
    let base = ISO8601DateFormatter().date(from: "2026-11-26T10:00:00Z")!
    #expect(Transcript.parseTimestamp("2026-11-26T10:00:00.250Z") == base.addingTimeInterval(0.25))
    #expect(Transcript.parseTimestamp("2026-11-26T10:00:00Z") == base)
    #expect(Transcript.parseTimestamp("2026-11-26T12:00:00+02:00") == base)
    #expect(Transcript.parseTimestamp("garbage") == nil)
    #expect(Transcript.parseTimestamp("") == nil)
}

@Test func test_parse_assistantToolUse_toolActivityAndTokens() {
    let line = Fixture.assistant(id: "m1", at: "2026-11-26T11:00:00.000Z", blocks: [["type": "tool_use", "name": "Edit"]], stop: "tool_use")
    let event = Transcript.parse(line)
    #expect(event?.activity == .tool("Edit"))
    #expect(event?.tokens == 100)
    #expect(event?.model == "claude-opus-5-5")
    #expect(event?.messageId == "m1")
}

@Test func test_parse_assistantStops_thinkingOrWaiting() {
    let thinking = Fixture.assistant(id: "m", at: "2026-11-26T11:00:00Z", blocks: [["type": "thinking"]], stop: "tool_use")
    let streaming = Fixture.assistant(id: "m", at: "2026-11-26T11:00:00Z", blocks: [["type": "text", "text": "a"]], stop: nil)
    let done = Fixture.assistant(id: "m", at: "2026-11-26T11:00:00Z", blocks: [["type": "text", "text": "a"]], stop: "end_turn")
    let synthetic = Fixture.assistant(id: "m", at: "2026-11-26T11:00:00Z", blocks: [["type": "text", "text": "err"]], stop: "stop_sequence", model: "<synthetic>")
    #expect(Transcript.parse(thinking)?.activity == .thinking)
    #expect(Transcript.parse(streaming)?.activity == .thinking)
    #expect(Transcript.parse(done)?.activity == .waiting)
    #expect(Transcript.parse(synthetic)?.activity == .waiting)
    #expect(Transcript.parse(synthetic)?.model == nil)
}

@Test func test_parse_userLines_activityByContent() {
    let time = "2026-11-26T11:00:00Z"
    #expect(Transcript.parse(Fixture.user(at: time, content: [["type": "tool_result", "content": "x"]]))?.activity == .thinking)
    #expect(Transcript.parse(Fixture.user(at: time, content: "сделай сайт"))?.activity == .thinking)
    #expect(Transcript.parse(Fixture.user(at: time, content: [["type": "text", "text": "[Request interrupted by user]"]]))?.activity == .waiting)
    #expect(Transcript.parse(Fixture.user(at: time, content: "<command-name>/model</command-name>"))?.activity == .waiting)
    let meta = Transcript.parse(Fixture.user(at: time, content: "hook", meta: true))
    #expect(meta != nil)
    #expect(meta?.activity == nil)
}

@Test func test_parse_otherLineTypes_nil() {
    #expect(Transcript.parse(Fixture.json(["type": "file-history-snapshot", "timestamp": "2026-11-26T11:00:00Z"])) == nil)
    #expect(Transcript.parse(Data("not json".utf8)) == nil)
    let bytes = Data(#"{"type":"summary","message":{}}"#.utf8)
    #expect(bytes.withUnsafeBytes { Transcript.parse($0) } == nil)
}

@Test func test_lineReader_partialLine_notConsumedUntilNewline() throws {
    let path = Fixture.tempFile([Data("a".utf8), Data("bb".utf8), Data("ccc".utf8)], trailingNewline: false)
    var lines: [String] = []
    let first = LineReader.read(path: path, from: 0) { lines.append(String(decoding: $0, as: UTF8.self)) }
    #expect(lines == ["a", "bb"])
    #expect(first == 5)
    let handle = try FileHandle(forWritingTo: URL(fileURLWithPath: path))
    try handle.seekToEnd()
    try handle.write(contentsOf: Data("\n".utf8))
    try handle.close()
    lines = []
    let second = LineReader.read(path: path, from: 5) { lines.append(String(decoding: $0, as: UTF8.self)) }
    #expect(lines == ["ccc"])
    #expect(second == 9)
}

@Test func test_lineReader_offsetPastEnd_restartsFromZero_missingFile_nil() {
    let path = Fixture.tempFile([Data("a".utf8)])
    var lines: [String] = []
    #expect(LineReader.read(path: path, from: 100) { lines.append(String(decoding: $0, as: UTF8.self)) } == 2)
    #expect(lines == ["a"])
    #expect(LineReader.read(path: "/nonexistent/x.jsonl", from: 0) { _ in } == nil)
}

@Test func test_lineReader_lineLongerThanChunk_readWhole() {
    let long = Data(repeating: UInt8(ascii: "x"), count: LineReader.chunkSize * 2 + 10)
    let path = Fixture.tempFile([long, Data("b".utf8), Data("c".utf8)], trailingNewline: false)
    var lengths: [Int] = []
    let consumed = LineReader.read(path: path, from: 0) { lengths.append($0.count) }
    #expect(lengths == [long.count, 1])
    #expect(consumed == UInt64(long.count + 3))
}

@Test func test_lineReader_emptyFile_offsetZero() {
    let path = Fixture.tempFile([], trailingNewline: false)
    var calls = 0
    #expect(LineReader.read(path: path, from: 0) { _ in calls += 1 } == 0)
    #expect(calls == 0)
}

@Test func test_process_sameMessageInTwoLines_countsTokensOnce() {
    let path = Fixture.tempFile([
        Fixture.assistant(id: "m1", at: "2026-11-26T11:00:00.000Z", blocks: [["type": "thinking"]], stop: "tool_use"),
        Fixture.assistant(id: "m1", at: "2026-11-26T11:00:00.100Z", blocks: [["type": "tool_use", "name": "Edit"]], stop: "tool_use"),
    ])
    let tracker = Fixture.tracker()
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.state.tokens == 100)
    #expect(tracker.state.files[path]?.activity == .tool("Edit"))
    #expect(tracker.drainNewlySeen() == ["m1"])
    #expect(tracker.drainNewlySeen().isEmpty)
}

@Test func test_process_lineBeforeLocalMidnight_notCounted() {
    let path = Fixture.tempFile([
        Fixture.assistant(id: "old", at: "2026-11-25T21:30:00Z", blocks: [["type": "text", "text": "a"]], stop: "end_turn"),
        Fixture.assistant(id: "new", at: "2026-11-25T22:30:00Z", blocks: [["type": "text", "text": "a"]], stop: "end_turn"),
    ])
    let tracker = Fixture.tracker()
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.state.tokens == 100)
    #expect(tracker.seen == ["new"])
}

@Test func test_process_partialLine_countedAfterNewline() throws {
    let line = Fixture.assistant(id: "m1", at: "2026-11-26T11:00:00Z", blocks: [["type": "tool_use", "name": "Bash"]], stop: "tool_use")
    let path = Fixture.tempFile([line], trailingNewline: false)
    let tracker = Fixture.tracker()
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.state.tokens == 0)
    #expect(tracker.state.files[path]?.offset == 0)
    let handle = try FileHandle(forWritingTo: URL(fileURLWithPath: path))
    try handle.seekToEnd()
    try handle.write(contentsOf: Data("\n".utf8))
    try handle.close()
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.state.tokens == 100)
    #expect(tracker.state.files[path]?.offset == UInt64(line.count + 1))
}

@Test func test_process_fileRewrittenShorter_rereadsWithoutDoubleCount() throws {
    let first = Fixture.assistant(id: "m1", at: "2026-11-26T11:00:00Z", blocks: [["type": "tool_use", "name": "Read"]], stop: "tool_use")
    let second = Fixture.assistant(id: "m2", at: "2026-11-26T11:01:00Z", blocks: [["type": "tool_use", "name": "Read"]], stop: "tool_use")
    let path = Fixture.tempFile([first, second])
    let tracker = Fixture.tracker()
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.state.tokens == 200)
    try (first + Data("\n".utf8)).write(to: URL(fileURLWithPath: path))
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.state.tokens == 200)
    #expect(tracker.state.files[path]?.offset == UInt64(first.count + 1))
}

@Test func test_process_deletedFile_forgotten() throws {
    let path = Fixture.tempFile([Data("{}".utf8)])
    let tracker = Fixture.tracker()
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.state.files[path] != nil)
    try FileManager.default.removeItem(atPath: path)
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.state.files[path] == nil)
}

@Test func test_rollover_nextDay_resetsTokensKeepsFiles() {
    let path = Fixture.tempFile([Fixture.assistant(id: "m1", at: "2026-11-26T11:00:00Z", blocks: [], stop: "end_turn")])
    let tracker = Fixture.tracker()
    tracker.process(path: path, now: Fixture.now)
    #expect(tracker.rollover(now: Fixture.now) == false)
    #expect(tracker.rollover(now: Fixture.now.addingTimeInterval(86400)) == true)
    #expect(tracker.state.tokens == 0)
    #expect(tracker.seen.isEmpty)
    #expect(tracker.state.files[path] != nil)
}

@Test func test_init_savedStateFromOtherDay_startsAtZero() {
    let saved = TrackerState(day: "2026-11-25", tokens: 500, minutes: [1], files: [:])
    let tracker = Tracker(state: saved, seen: ["x"], now: Fixture.now, calendar: Fixture.calendar)
    #expect(tracker.state.tokens == 0)
    #expect(tracker.seen.isEmpty)
    let today = TrackerState(day: "2026-11-26", tokens: 500, minutes: [], files: [:])
    #expect(Tracker(state: today, seen: ["x"], now: Fixture.now, calendar: Fixture.calendar).state.tokens == 500)
}

func state(_ files: [String: FileState], minutes: Set<Int> = []) -> Tracker {
    Tracker(state: TrackerState(day: "2026-11-26", tokens: 5, minutes: minutes, files: files),
            seen: [], now: Fixture.now, calendar: Fixture.calendar)
}

@Test func test_snapshot_workingSessionBeatsNewerWaiting_subagentsNotCounted() throws {
    let config = try Fixture.config()
    let now = Fixture.now
    let snapshot = state([
        "a": FileState(subagent: false, touched: now, lastEvent: now - 60, activity: .tool("Edit"),
                       model: "claude-opus-5-5", cwd: Fixture.siteRoot + "/.claude/worktrees/w"),
        "b": FileState(subagent: false, touched: now, lastEvent: now - 10, activity: .waiting,
                       model: "claude-sonnet-4-5", cwd: "/tmp/school"),
        "c": FileState(subagent: true, touched: now, lastEvent: now - 5, activity: .thinking),
    ]).snapshot(now: now, config: config)
    #expect(snapshot.statusKey == "code")
    #expect(snapshot.sessions == 2)
    #expect(snapshot.site?.label == "example.com")
    #expect(snapshot.model == "Opus 5.5")
    #expect(snapshot.tokens == 5)
}

@Test func test_snapshot_onlyWaiting_waitStatusNoSiteForOtherFolder() throws {
    let config = try Fixture.config()
    let now = Fixture.now
    let snapshot = state([
        "b": FileState(subagent: false, touched: now, lastEvent: now - 10, activity: .waiting,
                       model: "claude-sonnet-4-5", cwd: Fixture.siteRoot + "Other"),
    ]).snapshot(now: now, config: config)
    #expect(snapshot.statusKey == "wait")
    #expect(snapshot.site == nil)
}

@Test func test_snapshot_staleSession_idleSinceLastEvent() throws {
    let config = try Fixture.config()
    let now = Fixture.now
    let last = now - 11 * 60
    let snapshot = state([
        "a": FileState(subagent: false, touched: now, lastEvent: last, activity: .tool("Edit"),
                       model: "claude-opus-5-5", cwd: Fixture.siteRoot),
    ]).snapshot(now: now, config: config)
    #expect(snapshot.statusKey == "idle")
    #expect(snapshot.sessions == 0)
    #expect(snapshot.since == last)
    #expect(snapshot.site?.label == "example.com")
}

@Test func test_snapshot_noSessions_idleWithoutModel() throws {
    let snapshot = state([:]).snapshot(now: Fixture.now, config: try Fixture.config())
    #expect(snapshot.statusKey == "idle")
    #expect(snapshot.model == nil)
    #expect(snapshot.since == nil)
    #expect(snapshot.lastEvent == nil)
}

@Test func test_snapshot_streak_startsAfterLastLongGap() throws {
    let config = try Fixture.config()
    let now = Fixture.now
    let minute = Tracker.minute(of: now)
    let snapshot = state([
        "a": FileState(subagent: false, touched: now, lastEvent: now, activity: .thinking),
    ], minutes: [minute, minute - 4, minute - 5, minute - 30]).snapshot(now: now, config: config)
    #expect(snapshot.since == Date(timeIntervalSince1970: Double(minute - 5) * 60))
}

@Test func test_prune_streakLongerThanDay_keepsStreakStart() throws {
    let config = try Fixture.config()
    let now = Fixture.now
    let minute = Tracker.minute(of: now)
    let start = minute - 25 * 60
    let tracker = state([
        "a": FileState(subagent: false, touched: now, lastEvent: now, activity: .thinking),
    ], minutes: Set(stride(from: start, through: minute, by: 15)))
    tracker.prune(now: now, gapMinutes: 20)
    #expect(tracker.state.minutes.min() == start)
    #expect(tracker.snapshot(now: now, config: config).since == Date(timeIntervalSince1970: Double(start) * 60))
}

@Test func test_prune_finishedStreakOlderThanDay_dropped() throws {
    let now = Fixture.now
    let minute = Tracker.minute(of: now)
    let old = Set(stride(from: minute - 30 * 60, through: minute - 25 * 60, by: 15))
    let tracker = state([:], minutes: old.union([minute - 60]))
    tracker.prune(now: now, gapMinutes: 20)
    #expect(tracker.state.minutes == [minute - 60])
}

@Test func test_statusKey_toolNames_mapped() throws {
    let config = try Fixture.config()
    #expect(config.statusKey(forTool: "Edit") == "code")
    #expect(config.statusKey(forTool: "mcp__Claude_Browser__navigate") == "browser")
    #expect(config.statusKey(forTool: "SomethingNew") == "work")
}

@Test func test_exampleConfig_placeholderOrBadId_rejected_realId_accepted() throws {
    #expect(throws: ConfigError.self) { try Config.load(from: Fixture.configURL) }
    var object = try JSONSerialization.jsonObject(with: Data(contentsOf: Fixture.configURL)) as! [String: Any]
    let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".json")
    object["clientId"] = "1234567890123456789"
    try Fixture.json(object).write(to: url)
    #expect(try Config.load(from: url).clientId == "1234567890123456789")
    object["clientId"] = "12345678901234567x"
    try Fixture.json(object).write(to: url)
    #expect(throws: ConfigError.self) { try Config.load(from: url) }
}

@Test func test_config_russianWithoutFewForm_rejected_withFew_accepted() throws {
    var object = try JSONSerialization.jsonObject(with: Data(contentsOf: Fixture.configURL)) as! [String: Any]
    let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".json")
    object["clientId"] = "1234567890123456789"
    var texts = object["texts"] as! [String: Any]
    texts["language"] = "ru"
    object["texts"] = texts
    try Fixture.json(object).write(to: url)
    #expect(throws: ConfigError.self) { try Config.load(from: url) }
    texts["sessions"] = ["one": "{n} сессия", "few": "{n} сессии", "many": "{n} сессий"]
    texts["tokens"] = ["one": "{n} токен", "few": "{n} токена", "many": "{n} токенов"]
    object["texts"] = texts
    try Fixture.json(object).write(to: url)
    #expect(try Config.load(from: url).texts.language == .ru)
}

@Test func test_plural_englishForms() {
    let forms = PluralText(one: "{n} session", few: nil, many: "{n} sessions")
    #expect([0, 1, 2, 11, 21].map { Presence.plural($0, forms, .en) } == [
        "0 sessions", "1 session", "2 sessions", "11 sessions", "21 sessions",
    ])
}

@Test func test_plural_russianForms() {
    let forms = PluralText(one: "{n} сессия", few: "{n} сессии", many: "{n} сессий")
    #expect([0, 1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 111].map { Presence.plural($0, forms, .ru) } == [
        "0 сессий", "1 сессия", "2 сессии", "4 сессии", "5 сессий", "11 сессий",
        "12 сессий", "14 сессий", "21 сессия", "22 сессии", "25 сессий", "111 сессий",
    ])
}

@Test func test_tokens_englishShortForms() throws {
    let texts = try Fixture.config().texts
    #expect(Presence.tokens(0, texts) == "0 tokens today")
    #expect(Presence.tokens(1, texts) == "1 token today")
    #expect(Presence.tokens(532, texts) == "532 tokens today")
    #expect(Presence.tokens(12_400, texts) == "12.4K tokens today")
    #expect(Presence.tokens(250_000, texts) == "250K tokens today")
    #expect(Presence.tokens(999_950, texts) == "1M tokens today")
    #expect(Presence.tokens(2_140_000_000, texts) == "2.1B tokens today")
}

@Test func test_tokens_russianShortForms() {
    let texts = Fixture.russianTexts
    #expect(Presence.tokens(0, texts) == "0 токенов сегодня")
    #expect(Presence.tokens(1, texts) == "1 токен сегодня")
    #expect(Presence.tokens(532, texts) == "532 токена сегодня")
    #expect(Presence.tokens(12_400, texts) == "12,4 тыс. токенов сегодня")
    #expect(Presence.tokens(250_000, texts) == "250 тыс. токенов сегодня")
    #expect(Presence.tokens(999_950, texts) == "1 млн токенов сегодня")
    #expect(Presence.tokens(1_000_000, texts) == "1 млн токенов сегодня")
    #expect(Presence.tokens(2_140_000_000, texts) == "2,1 млрд токенов сегодня")
}

@Test func test_payload_rotatesLines_andHidesFolderPaths() throws {
    let config = try Fixture.config()
    let snapshot = Snapshot(statusKey: "code", model: "Opus 5.5", site: config.site(forCwd: Fixture.siteRoot + "/secret"),
                            sessions: 3, tokens: 2_140_000_000, since: Fixture.now, lastEvent: Fixture.now)
    let lines = (0..<5).compactMap { Presence.payload(snapshot, config, frame: $0)?.state }
    #expect(lines == ["Opus 5.5", "3 active sessions", "2.1B tokens today", "example.com", "Opus 5.5"])
    let payload = try #require(Presence.payload(snapshot, config, frame: 0))
    #expect(payload.details == "Writing code")
    #expect(payload.largeImage.hasSuffix("/assets/building.gif"))
    let activity = Presence.activityJSON(payload)
    let text = String(decoding: Fixture.json(activity), as: UTF8.self)
    #expect(!text.contains("Developer"))
    #expect(!text.contains("secret"))
    #expect(activity["name"] as? String == "Claude Code")
    #expect((activity["buttons"] as? [[String: String]])?.first?["url"] == "https://example.com")
    #expect((activity["timestamps"] as? [String: Int])?["start"] == Int(Fixture.now.timeIntervalSince1970 * 1000))
}

@Test func test_payload_noSite_noButton() throws {
    let config = try Fixture.config()
    let snapshot = Snapshot(statusKey: "idle", model: nil, site: nil, sessions: 0, tokens: 7, since: nil, lastEvent: nil)
    let payload = try #require(Presence.payload(snapshot, config, frame: 3))
    #expect(payload.state == "7 tokens today")
    #expect(payload.largeText == "Claude Code")
    let activity = Presence.activityJSON(payload)
    #expect(activity["buttons"] == nil)
    #expect(activity["timestamps"] == nil)
}

@Test func test_ipcFrame_roundTrip_partial_corrupt() {
    let encoded = IPCFrame.encode(op: 1, payload: Data("{\"a\":1}".utf8))
    var buffer = encoded + encoded.prefix(5)
    let frames = IPCFrame.decode(&buffer)
    #expect(frames == [IPCFrame(op: 1, payload: Data("{\"a\":1}".utf8))])
    #expect(buffer.count == 5)
    var corrupt = IPCFrame.encode(op: 1, payload: Data()).prefix(4) + Data([0xFF, 0xFF, 0xFF, 0x7F])
    #expect(IPCFrame.decode(&corrupt) == nil)
}

@Test func test_discordClient_noSocketFile_reportsGone() throws {
    let queue = DispatchQueue(label: "discord-test")
    let client = DiscordClient(clientId: "1", queue: queue, directory: try Fixture.socketDirectory()) { _ in }
    var gone = 0
    client.onSocketGone = { gone += 1 }
    queue.sync { client.start() }
    #expect(gone == 1)
}

@Test func test_discordClient_staleSocketFile_keepsWaiting() throws {
    let directory = try Fixture.socketDirectory()
    Fixture.staleSocket(at: DiscordClient.socketPaths(in: directory)[0])
    let queue = DispatchQueue(label: "discord-test")
    let client = DiscordClient(clientId: "1", queue: queue, directory: directory) { _ in }
    var gone = 0
    client.onSocketGone = { gone += 1 }
    queue.sync { client.start() }
    #expect(gone == 0)
    #expect(!client.isReady)
}

@Test func test_store_saveLoad_roundTripAndAppendsSeen() throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let store = Store(directory: directory)
    let saved = TrackerState(day: "2026-11-26", tokens: 42, minutes: [7],
                             files: ["/p": FileState(offset: 9, subagent: false, touched: Fixture.now, activity: .tool("Edit"))])
    try store.save(saved, newlySeen: ["a", "b"])
    try store.save(saved, newlySeen: ["c"])
    let loaded = store.load()
    #expect(loaded.state == saved)
    #expect(loaded.seen == ["a", "b", "c"])
    try store.save(TrackerState(day: "2026-11-27", tokens: 0, minutes: [], files: [:]), newlySeen: ["d"])
    #expect(store.load().seen == ["d"])
    #expect(!FileManager.default.fileExists(atPath: directory.appendingPathComponent("seen-2026-11-26.txt").path))
}

let githubButton = ["label": "GitHub", "url": "https://github.com/example"]

func configWithButtons(_ buttons: [[String: String]]?) throws -> Config {
    var object = try JSONSerialization.jsonObject(with: Data(contentsOf: Fixture.configURL)) as! [String: Any]
    object["clientId"] = "1234567890123456789"
    object["buttons"] = buttons
    let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".json")
    defer { try? FileManager.default.removeItem(at: url) }
    try Fixture.json(object).write(to: url)
    return try Config.load(from: url)
}

@Test func test_payload_siteAndGithubButton_siteFirst() throws {
    let config = try configWithButtons([githubButton])
    let snapshot = Snapshot(statusKey: "code", model: "Opus 5.5", site: config.site(forCwd: Fixture.siteRoot),
                            sessions: 1, tokens: 5, since: nil, lastEvent: nil)
    let activity = Presence.activityJSON(try #require(Presence.payload(snapshot, config, frame: 0)))
    #expect(activity["buttons"] as? [[String: String]] == [["label": "example.com", "url": "https://example.com"], githubButton])
}

@Test func test_payload_noSite_githubButtonOnly() throws {
    let config = try configWithButtons([githubButton])
    let snapshot = Snapshot(statusKey: "idle", model: nil, site: nil, sessions: 0, tokens: 7, since: nil, lastEvent: nil)
    let activity = Presence.activityJSON(try #require(Presence.payload(snapshot, config, frame: 0)))
    #expect(activity["buttons"] as? [[String: String]] == [githubButton])
}

@Test func test_payload_siteAndTwoButtons_cappedAtTwo() throws {
    let config = try configWithButtons([githubButton, ["label": "Blog", "url": "https://blog.example.com"]])
    let snapshot = Snapshot(statusKey: "code", model: nil, site: config.site(forCwd: Fixture.siteRoot),
                            sessions: 1, tokens: 5, since: nil, lastEvent: nil)
    let payload = try #require(Presence.payload(snapshot, config, frame: 0))
    #expect(payload.buttons.map(\.label) == ["example.com", "GitHub"])
}

@Test func test_config_withoutButtonsKey_loadsWithoutButtons() throws {
    let config = try configWithButtons(nil)
    #expect(config.buttons == nil)
    let snapshot = Snapshot(statusKey: "idle", model: nil, site: nil, sessions: 0, tokens: 7, since: nil, lastEvent: nil)
    #expect(Presence.activityJSON(try #require(Presence.payload(snapshot, config, frame: 0)))["buttons"] == nil)
}

@Test func test_config_badButtons_rejected() throws {
    let bad: [[[String: String]]] = [
        [["label": "", "url": "https://example.com"]],
        [["label": String(repeating: "a", count: 33), "url": "https://example.com"]],
        [["label": "x", "url": "ftp://example.com"]],
        [["label": "x", "url": "github.com/example"]],
        [["label": "x", "url": "https://example.com/" + String(repeating: "a", count: 512)]],
        [githubButton, githubButton, githubButton],
    ]
    for buttons in bad {
        #expect(throws: ConfigError.self) { try configWithButtons(buttons) }
    }
    #expect(try configWithButtons([["label": String(repeating: "a", count: 32), "url": "https://example.com"]]).buttons?.count == 1)
}
