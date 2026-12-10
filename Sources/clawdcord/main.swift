import AppKit
import StatusCore

let debugEnabled = ProcessInfo.processInfo.environment["CLAWDCORD_DEBUG"] != nil
let socketsFlag = "--discord-sockets"
var lastReport = ""
let reportStamp = ISO8601DateFormatter()

func report(_ message: String) {
    guard message != lastReport else { return }
    lastReport = message
    let stamp = reportStamp.string(from: Date())
    FileHandle.standardError.write(Data("\(stamp) \(message)\n".utf8))
}

final class Daemon {
    static let saveDelay: TimeInterval = 60
    static let minSendInterval: TimeInterval = 4
    static let streamLatency: CFTimeInterval = 2
    static let rotationLeeway = DispatchTimeInterval.seconds(1)
    static let transcriptExtension = "jsonl"
    static let keySeparator = "|"

    let config: Config
    let store: Store
    let tracker: Tracker
    let discord: DiscordClient
    let projectsDir: String
    let claudeBundleId: String
    var claudeRunning = false
    var stream: FSEventStreamRef?
    var rotation: DispatchSourceTimer?
    var frame = 0
    var lastSend = Date.distantPast
    var sendScheduled = false
    var saveScheduled = false
    var shownKey: String?
    var observers: [NSObjectProtocol] = []
    var signalSources: [DispatchSourceSignal] = []

    init(config: Config, store: Store, tracker: Tracker) {
        self.config = config
        self.store = store
        self.tracker = tracker
        self.discord = DiscordClient(clientId: config.clientId, log: report)
        self.projectsDir = URL(fileURLWithPath: Config.expand(config.projectsDir)).resolvingSymlinksInPath().path
        self.claudeBundleId = config.claudeBundleId ?? Config.defaultClaudeBundleId
    }

    func start() {
        discord.onStateChange = { [weak self] in self?.update(force: true) }
        discord.onSocketGone = { [weak self] in
            report("discord: closed")
            self?.shutdown()
        }
        discord.start()
        let began = Date()
        let paths = transcriptPaths(since: Calendar.current.startOfDay(for: began)).union(tracker.state.files.keys)
        paths.forEach { tracker.process(path: $0, now: began) }
        report("caught up \(paths.count) files in \(String(format: "%.1f", Date().timeIntervalSince(began))) s")
        scheduleSave()
        claudeRunning = NSWorkspace.shared.runningApplications.contains { $0.bundleIdentifier == claudeBundleId }
        observeWorkspace()
        startStream()
        handleSignals()
    }

    func transcriptPaths(since start: Date) -> Set<String> {
        let keys: Set<URLResourceKey> = [.contentModificationDateKey]
        guard let enumerator = FileManager.default.enumerator(
            at: URL(fileURLWithPath: projectsDir), includingPropertiesForKeys: Array(keys)) else { return [] }
        var paths = Set<String>()
        for case let url as URL in enumerator where url.pathExtension == Daemon.transcriptExtension {
            guard let modified = try? url.resourceValues(forKeys: keys).contentModificationDate, modified >= start else { continue }
            paths.insert(url.path)
        }
        return paths
    }

    func startStream() {
        var context = FSEventStreamContext(version: 0, info: Unmanaged.passUnretained(self).toOpaque(),
                                           retain: nil, release: nil, copyDescription: nil)
        let callback: FSEventStreamCallback = { _, info, count, paths, flags, _ in
            guard let info else { return }
            let daemon = Unmanaged<Daemon>.fromOpaque(info).takeUnretainedValue()
            let list = (Unmanaged<NSArray>.fromOpaque(paths).takeUnretainedValue() as? [String]) ?? []
            let rescan = UnsafeBufferPointer(start: flags, count: count).contains {
                $0 & FSEventStreamEventFlags(kFSEventStreamEventFlagMustScanSubDirs) != 0
            }
            daemon.filesChanged(list, rescan: rescan)
        }
        let flags = FSEventStreamCreateFlags(kFSEventStreamCreateFlagFileEvents | kFSEventStreamCreateFlagUseCFTypes)
        guard let created = FSEventStreamCreate(nil, callback, &context, [projectsDir] as CFArray,
                                                FSEventStreamEventId(kFSEventStreamEventIdSinceNow),
                                                Daemon.streamLatency, flags) else {
            report("cannot watch transcripts")
            return
        }
        FSEventStreamSetDispatchQueue(created, DispatchQueue.main)
        FSEventStreamStart(created)
        stream = created
    }

    func filesChanged(_ paths: [String], rescan: Bool) {
        let now = Date()
        let processed = autoreleasepool { () -> Bool in
            let targets = rescan
                ? transcriptPaths(since: Calendar.current.startOfDay(for: now)).union(tracker.state.files.keys)
                : Set(paths.filter { $0.hasSuffix("." + Daemon.transcriptExtension) })
            targets.forEach { tracker.process(path: $0, now: now) }
            return !targets.isEmpty
        }
        guard processed else { return }
        if rescan { relieveMemory() }
        scheduleSave()
        update(force: false)
    }

    func observeWorkspace() {
        let center = NSWorkspace.shared.notificationCenter
        for name in [NSWorkspace.didLaunchApplicationNotification, NSWorkspace.didTerminateApplicationNotification] {
            observers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                guard let self,
                      let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
                      app.bundleIdentifier == self.claudeBundleId else { return }
                self.claudeRunning = name == NSWorkspace.didLaunchApplicationNotification
                report("claude app running: \(self.claudeRunning)")
                self.update(force: false)
            })
        }
    }

    func handleSignals() {
        for signalNumber in [SIGTERM, SIGINT] {
            signal(signalNumber, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .main)
            source.setEventHandler { [weak self] in self?.shutdown() }
            source.resume()
            signalSources.append(source)
        }
    }

    func visibleSnapshot(now: Date) -> Snapshot? {
        if tracker.rollover(now: now) { scheduleSave() }
        guard discord.isReady else { return nil }
        let snapshot = tracker.snapshot(now: now, config: config)
        let recent = snapshot.lastEvent.map {
            now.timeIntervalSince($0) < config.hideAfterMinutes * Config.secondsPerMinute
        } ?? false
        return claudeRunning || recent ? snapshot : nil
    }

    func key(_ snapshot: Snapshot) -> String {
        [snapshot.statusKey, snapshot.site?.label ?? "", snapshot.model ?? ""].joined(separator: Daemon.keySeparator)
    }

    func update(force: Bool) {
        guard let snapshot = visibleSnapshot(now: Date()) else {
            hide()
            return
        }
        if force || shownKey != key(snapshot) { requestSend() }
        startRotation()
    }

    func requestSend() {
        let wait = Daemon.minSendInterval - Date().timeIntervalSince(lastSend)
        guard wait > 0 else {
            sendNow()
            return
        }
        guard !sendScheduled else { return }
        sendScheduled = true
        DispatchQueue.main.asyncAfter(deadline: .now() + wait) { [weak self] in
            self?.sendScheduled = false
            self?.sendNow()
        }
    }

    func sendNow() {
        let now = Date()
        guard let snapshot = visibleSnapshot(now: now),
              let payload = Presence.payload(snapshot, config, frame: frame) else {
            hide()
            return
        }
        discord.setActivity(Presence.activityJSON(payload))
        if debugEnabled { report("show: \(payload.details) / \(payload.state)") }
        lastSend = now
        shownKey = key(snapshot)
        startRotation()
    }

    func hide() {
        stopRotation()
        guard shownKey != nil else { return }
        discord.setActivity(nil)
        shownKey = nil
    }

    func startRotation() {
        guard rotation == nil else { return }
        let timer = DispatchSource.makeTimerSource(queue: .main)
        timer.schedule(deadline: .now() + config.rotateSeconds, repeating: config.rotateSeconds, leeway: Daemon.rotationLeeway)
        timer.setEventHandler { [weak self] in
            guard let self else { return }
            self.frame += 1
            self.requestSend()
        }
        timer.resume()
        rotation = timer
    }

    func stopRotation() {
        rotation?.cancel()
        rotation = nil
    }

    func scheduleSave() {
        guard !saveScheduled else { return }
        saveScheduled = true
        DispatchQueue.main.asyncAfter(deadline: .now() + Daemon.saveDelay) { [weak self] in
            self?.saveScheduled = false
            self?.save()
        }
    }

    func shutdown() {
        save()
        exit(EX_OK)
    }

    func save() {
        tracker.prune(now: Date(), gapMinutes: config.streakGapMinutes)
        do {
            try store.save(tracker.state, newlySeen: tracker.drainNewlySeen())
        } catch {
            report("save failed: \(error)")
        }
        relieveMemory()
    }

    func relieveMemory() {
        _ = malloc_zone_pressure_relief(nil, 0)
    }
}

signal(SIGPIPE, SIG_IGN)
if CommandLine.arguments.count == 2, CommandLine.arguments[1] == socketsFlag {
    guard let directory = DiscordClient.socketDirectory() else { exit(EX_OSERR) }
    DiscordClient.socketPaths(in: directory).forEach { print($0) }
    exit(EX_OK)
}
guard CommandLine.arguments.count == 2 else {
    report("usage: clawdcord <config.json> | \(socketsFlag)")
    exit(EX_USAGE)
}
let config: Config
do {
    config = try Config.load(from: URL(fileURLWithPath: CommandLine.arguments[1]))
} catch {
    report("config error: \(error)")
    exit(EX_CONFIG)
}
let store = Store(directory: URL(fileURLWithPath: Config.expand(config.stateDir ?? Config.defaultStateDir)))
let saved = store.load()
let daemon = Daemon(config: config, store: store, tracker: Tracker(state: saved.state, seen: saved.seen, now: Date()))
autoreleasepool { daemon.start() }
daemon.relieveMemory()
RunLoop.main.run()
