import Foundation

public struct FileState: Codable, Equatable {
    public var offset: UInt64
    public var subagent: Bool
    public var touched: Date
    public var lastEvent: Date?
    public var activity: Activity?
    public var model: String?
    public var cwd: String?

    public init(offset: UInt64 = 0, subagent: Bool, touched: Date, lastEvent: Date? = nil,
                activity: Activity? = nil, model: String? = nil, cwd: String? = nil) {
        self.offset = offset
        self.subagent = subagent
        self.touched = touched
        self.lastEvent = lastEvent
        self.activity = activity
        self.model = model
        self.cwd = cwd
    }
}

public struct TrackerState: Codable, Equatable {
    public var day: String
    public var tokens: Int
    public var minutes: Set<Int>
    public var files: [String: FileState]

    public init(day: String, tokens: Int, minutes: Set<Int>, files: [String: FileState]) {
        self.day = day
        self.tokens = tokens
        self.minutes = minutes
        self.files = files
    }
}

public struct Snapshot: Equatable {
    public var statusKey: String
    public var model: String?
    public var site: Site?
    public var sessions: Int
    public var tokens: Int
    public var since: Date?
    public var lastEvent: Date?
}

public final class Tracker {
    static let subagentMarker = "/subagents/"
    static let minuteWindow = 24 * 60
    static let fileKeepSeconds: TimeInterval = 3 * 24 * 3600

    public private(set) var state: TrackerState
    public private(set) var seen: Set<String>
    private var newlySeen: [String] = []
    let calendar: Calendar

    public init(state saved: TrackerState?, seen savedSeen: Set<String>, now: Date, calendar: Calendar = .current) {
        self.calendar = calendar
        let day = Tracker.dayKey(now, calendar)
        if let saved, saved.day == day {
            state = saved
            seen = savedSeen
        } else {
            state = TrackerState(day: day, tokens: 0, minutes: saved?.minutes ?? [], files: saved?.files ?? [:])
            seen = []
        }
    }

    public static func dayKey(_ date: Date, _ calendar: Calendar) -> String {
        let parts = calendar.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", parts.year ?? 0, parts.month ?? 0, parts.day ?? 0)
    }

    static func minute(of date: Date) -> Int {
        Int(date.timeIntervalSince1970 / Config.secondsPerMinute)
    }

    @discardableResult
    public func rollover(now: Date) -> Bool {
        let day = Tracker.dayKey(now, calendar)
        guard day != state.day else { return false }
        state.day = day
        state.tokens = 0
        seen = []
        newlySeen = []
        return true
    }

    public func drainNewlySeen() -> [String] {
        defer { newlySeen = [] }
        return newlySeen
    }

    public func process(path: String, now: Date) {
        rollover(now: now)
        var file = state.files[path] ?? FileState(subagent: path.contains(Tracker.subagentMarker), touched: now)
        let start = file.offset
        let todayStart = calendar.startOfDay(for: now)
        let nowMinute = Tracker.minute(of: now)
        let offset = LineReader.read(path: path, from: start) { bytes in
            guard let event = Transcript.parse(bytes) else { return }
            apply(event, to: &file, todayStart: todayStart, nowMinute: nowMinute)
        }
        guard let offset else {
            state.files[path] = nil
            return
        }
        file.offset = offset
        file.touched = now
        state.files[path] = file
    }

    func apply(_ event: LineEvent, to file: inout FileState, todayStart: Date, nowMinute: Int) {
        if event.tokens > 0, event.date >= todayStart, let id = event.messageId, seen.insert(id).inserted {
            state.tokens += event.tokens
            newlySeen.append(id)
        }
        guard let activity = event.activity, !event.sidechain else { return }
        let minute = Tracker.minute(of: event.date)
        if minute > nowMinute - Tracker.minuteWindow { state.minutes.insert(minute) }
        if let last = file.lastEvent, event.date < last { return }
        file.lastEvent = event.date
        file.activity = activity
        if let model = event.model { file.model = model }
        if let cwd = event.cwd { file.cwd = cwd }
    }

    public func prune(now: Date, gapMinutes: Double) {
        let fileLimit = now.addingTimeInterval(-Tracker.fileKeepSeconds)
        state.files = state.files.filter { $0.value.touched >= fileLimit }
        let nowMinute = Tracker.minute(of: now)
        var keepFrom = nowMinute - Tracker.minuteWindow + 1
        if let newest = state.minutes.max(), Double(nowMinute - newest) <= gapMinutes,
           let start = streakStartMinute(gapMinutes: gapMinutes) {
            keepFrom = min(keepFrom, start)
        }
        state.minutes = state.minutes.filter { $0 >= keepFrom }
    }

    public func snapshot(now: Date, config: Config) -> Snapshot {
        let activeLimit = now.addingTimeInterval(-config.activeMinutes * Config.secondsPerMinute)
        let sessions = state.files.values.compactMap { file -> (file: FileState, last: Date)? in
            guard !file.subagent, let last = file.lastEvent else { return nil }
            return (file, last)
        }
        let active = sessions.filter { $0.last >= activeLimit }
        let latest = sessions.max { $0.last < $1.last }
        let focus = active.max { lhs, rhs in
            let lhsWorking = lhs.file.activity != .waiting
            let rhsWorking = rhs.file.activity != .waiting
            return lhsWorking != rhsWorking ? !lhsWorking : lhs.last < rhs.last
        }
        let statusKey: String
        switch focus?.file.activity {
        case .tool(let name)?: statusKey = config.statusKey(forTool: name)
        case .thinking?: statusKey = StatusKey.think
        case .waiting?: statusKey = StatusKey.wait
        case nil: statusKey = StatusKey.idle
        }
        let source = focus ?? latest
        return Snapshot(
            statusKey: statusKey,
            model: Transcript.displayModel(source?.file.model ?? latest?.file.model),
            site: config.site(forCwd: source?.file.cwd),
            sessions: active.count,
            tokens: state.tokens,
            since: focus == nil ? latest?.last : streakStart(gapMinutes: config.streakGapMinutes),
            lastEvent: latest?.last
        )
    }

    func streakStart(gapMinutes: Double) -> Date? {
        streakStartMinute(gapMinutes: gapMinutes).map { Date(timeIntervalSince1970: Double($0) * Config.secondsPerMinute) }
    }

    func streakStartMinute(gapMinutes: Double) -> Int? {
        let sorted = state.minutes.sorted(by: >)
        guard var start = sorted.first else { return nil }
        for minute in sorted.dropFirst() {
            guard Double(start - minute) <= gapMinutes else { break }
            start = minute
        }
        return start
    }
}
