import Foundation

public struct Store {
    static let stateName = "state.json"
    static let seenPrefix = "seen-"
    static let seenSuffix = ".txt"

    public let directory: URL

    public init(directory: URL) {
        self.directory = directory
    }

    var stateURL: URL { directory.appendingPathComponent(Store.stateName) }

    func seenURL(_ day: String) -> URL {
        directory.appendingPathComponent(Store.seenPrefix + day + Store.seenSuffix)
    }

    public func load() -> (state: TrackerState?, seen: Set<String>) {
        guard let data = try? Data(contentsOf: stateURL),
              let state = try? JSONDecoder().decode(TrackerState.self, from: data) else { return (nil, []) }
        let text = (try? String(contentsOf: seenURL(state.day), encoding: .utf8)) ?? ""
        return (state, Set(text.split(separator: "\n").map(String.init)))
    }

    public func save(_ state: TrackerState, newlySeen: [String]) throws {
        let manager = FileManager.default
        try manager.createDirectory(at: directory, withIntermediateDirectories: true)
        try JSONEncoder().encode(state).write(to: stateURL, options: .atomic)
        let seenFile = seenURL(state.day)
        if !newlySeen.isEmpty {
            let chunk = Data((newlySeen.joined(separator: "\n") + "\n").utf8)
            if let handle = try? FileHandle(forWritingTo: seenFile) {
                defer { try? handle.close() }
                try handle.seekToEnd()
                try handle.write(contentsOf: chunk)
            } else {
                try chunk.write(to: seenFile)
            }
        }
        let names = (try? manager.contentsOfDirectory(atPath: directory.path)) ?? []
        for name in names where name.hasPrefix(Store.seenPrefix) && name != seenFile.lastPathComponent {
            try? manager.removeItem(at: directory.appendingPathComponent(name))
        }
    }
}
