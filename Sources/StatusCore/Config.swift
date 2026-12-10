import Foundation

public struct Site: Decodable, Equatable {
    public let path: String
    public let label: String
    public let url: String

    public var link: Link { Link(label: label, url: url) }
}

public struct Link: Decodable, Equatable {
    public let label: String
    public let url: String
}

public struct StatusStyle: Decodable, Equatable {
    public let text: String
    public let image: String
}

public struct PluralText: Decodable, Equatable {
    public let one: String
    public let few: String?
    public let many: String
}

public enum TextLanguage: String, Decodable {
    case en
    case ru

    public var usesFew: Bool { self == .ru }
}

public struct Texts: Decodable, Equatable {
    public let title: String
    public let language: TextLanguage
    public let sessions: PluralText
    public let tokens: PluralText
    public let thousand: String
    public let million: String
    public let billion: String
}

public enum StatusKey {
    public static let think = "think"
    public static let wait = "wait"
    public static let idle = "idle"
}

public struct ConfigError: Error, CustomStringConvertible {
    public let description: String
}

public struct Config: Decodable {
    public static let minRotateSeconds: Double = 5
    public static let secondsPerMinute: Double = 60
    static let clientIdLengths = 17...20
    public static let maxButtons = 2
    static let buttonLabelLengths = 1...32
    static let buttonURLLengths = 1...512
    static let buttonSchemes: Set<String> = ["http", "https"]
    public static let defaultClaudeBundleId = "com.anthropic.claudefordesktop"
    public static let defaultStateDir = "~/Library/Application Support/clawdcord"

    public let clientId: String
    public let rotateSeconds: Double
    public let activeMinutes: Double
    public let streakGapMinutes: Double
    public let hideAfterMinutes: Double
    public let claudeBundleId: String?
    public let projectsDir: String
    public let stateDir: String?
    public let sites: [Site]
    public let buttons: [Link]?
    public let statuses: [String: StatusStyle]
    public let tools: [String: String]
    public let defaultTool: String
    public let texts: Texts

    public static func load(from url: URL) throws -> Config {
        let config = try JSONDecoder().decode(Config.self, from: Data(contentsOf: url))
        try config.validate()
        return config
    }

    public func validate() throws {
        guard Config.clientIdLengths.contains(clientId.count), clientId.allSatisfy(\.isASCII), clientId.allSatisfy(\.isNumber) else {
            throw ConfigError(description: "clientId must be the Discord Application ID")
        }
        guard rotateSeconds >= Config.minRotateSeconds else {
            throw ConfigError(description: "rotateSeconds must be at least \(Config.minRotateSeconds)")
        }
        let needed = Set([StatusKey.think, StatusKey.wait, StatusKey.idle, defaultTool]).union(tools.values)
        let missing = needed.subtracting(statuses.keys)
        guard missing.isEmpty else {
            throw ConfigError(description: "statuses missing: \(missing.sorted().joined(separator: ", "))")
        }
        let extra = buttons ?? []
        guard extra.count <= Config.maxButtons else {
            throw ConfigError(description: "buttons: Discord shows at most \(Config.maxButtons)")
        }
        if let bad = (sites.map(\.link) + extra).first(where: { !Config.isValidButton($0) }) {
            throw ConfigError(description: "button \"\(bad.label)\": label must be 1-32 characters, url an http(s) link up to 512")
        }
        guard !texts.language.usesFew || [texts.sessions, texts.tokens].allSatisfy({ $0.few != nil }) else {
            throw ConfigError(description: "texts: language \(texts.language.rawValue) needs the few form")
        }
    }

    static func isValidButton(_ link: Link) -> Bool {
        guard buttonLabelLengths.contains(link.label.count), buttonURLLengths.contains(link.url.count),
              let scheme = URL(string: link.url)?.scheme?.lowercased() else { return false }
        return buttonSchemes.contains(scheme)
    }

    public static func expand(_ path: String) -> String {
        (path as NSString).expandingTildeInPath
    }

    public func site(forCwd cwd: String?) -> Site? {
        guard let cwd else { return nil }
        return sites.first { site in
            let root = Config.expand(site.path)
            return cwd == root || cwd.hasPrefix(root + "/")
        }
    }

    public func statusKey(forTool name: String) -> String {
        if let key = tools[name] { return key }
        let prefixed = tools.filter { pattern, _ in pattern.hasSuffix("*") && name.hasPrefix(pattern.dropLast()) }
        return prefixed.max { $0.key.count < $1.key.count }?.value ?? defaultTool
    }

    public func style(for key: String) -> StatusStyle? {
        statuses[key] ?? statuses[defaultTool]
    }
}
