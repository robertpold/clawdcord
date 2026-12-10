import Foundation

public struct ActivityPayload: Equatable {
    public var name: String
    public var details: String
    public var state: String
    public var largeImage: String
    public var largeText: String
    public var start: Date?
    public var buttons: [Link]
}

public enum Presence {
    static let numberPlaceholder = "{n}"
    static let fewEndings = 2...4
    static let teenEndings = 11...14
    static let wholeUnitsFrom = 100.0
    static let nextUnitAt = 1000.0
    static let shortFractionDigits = 1
    static let millisecondsPerSecond = 1000.0
    static var formatters: [TextLanguage: NumberFormatter] = [:]

    public static func plural(_ count: Int, _ forms: PluralText, _ language: TextLanguage) -> String {
        form(count, forms, language).replacingOccurrences(of: numberPlaceholder, with: String(count))
    }

    static func form(_ count: Int, _ forms: PluralText, _ language: TextLanguage) -> String {
        switch language {
        case .en:
            return count == 1 ? forms.one : forms.many
        case .ru:
            let lastTwo = count % 100
            let last = count % 10
            if teenEndings.contains(lastTwo) { return forms.many }
            if last == 1 { return forms.one }
            if fewEndings.contains(last) { return forms.few ?? forms.many }
            return forms.many
        }
    }

    public static func tokens(_ count: Int, _ texts: Texts) -> String {
        let units: [(scale: Double, format: String)] = [(1e9, texts.billion), (1e6, texts.million), (1e3, texts.thousand)]
        guard var index = units.firstIndex(where: { Double(count) >= $0.scale }) else {
            return plural(count, texts.tokens, texts.language)
        }
        var value = shortValue(Double(count) / units[index].scale)
        if value >= nextUnitAt, index > 0 {
            index -= 1
            value = shortValue(Double(count) / units[index].scale)
        }
        let number = formatter(for: texts.language).string(from: NSNumber(value: value)) ?? String(value)
        let short = units[index].format.replacingOccurrences(of: numberPlaceholder, with: number)
        return texts.tokens.many.replacingOccurrences(of: numberPlaceholder, with: short)
    }

    static func formatter(for language: TextLanguage) -> NumberFormatter {
        if let cached = formatters[language] { return cached }
        let formatter = NumberFormatter()
        formatter.locale = Locale(identifier: language.rawValue)
        formatter.numberStyle = .decimal
        formatter.maximumFractionDigits = shortFractionDigits
        formatters[language] = formatter
        return formatter
    }

    static func shortValue(_ value: Double) -> Double {
        value >= wholeUnitsFrom ? value.rounded() : (value * 10).rounded() / 10
    }

    public static func lines(_ snapshot: Snapshot, _ config: Config) -> [String] {
        var lines: [String] = []
        if let model = snapshot.model { lines.append(model) }
        if snapshot.sessions > 0 { lines.append(plural(snapshot.sessions, config.texts.sessions, config.texts.language)) }
        lines.append(tokens(snapshot.tokens, config.texts))
        if let site = snapshot.site { lines.append(site.label) }
        return lines
    }

    public static func payload(_ snapshot: Snapshot, _ config: Config, frame: Int) -> ActivityPayload? {
        guard let style = config.style(for: snapshot.statusKey) else { return nil }
        let lines = lines(snapshot, config)
        return ActivityPayload(
            name: config.texts.title,
            details: style.text,
            state: lines[abs(frame) % lines.count],
            largeImage: style.image,
            largeText: snapshot.site?.label ?? snapshot.model ?? config.texts.title,
            start: snapshot.since,
            buttons: Array(((snapshot.site.map { [$0.link] } ?? []) + (config.buttons ?? [])).prefix(Config.maxButtons))
        )
    }

    public static func activityJSON(_ payload: ActivityPayload) -> [String: Any] {
        var activity: [String: Any] = [
            "name": payload.name,
            "details": payload.details,
            "state": payload.state,
            "assets": ["large_image": payload.largeImage, "large_text": payload.largeText],
        ]
        if let start = payload.start {
            activity["timestamps"] = ["start": Int((start.timeIntervalSince1970 * millisecondsPerSecond).rounded())]
        }
        if !payload.buttons.isEmpty {
            activity["buttons"] = payload.buttons.map { ["label": $0.label, "url": $0.url] }
        }
        return activity
    }
}
