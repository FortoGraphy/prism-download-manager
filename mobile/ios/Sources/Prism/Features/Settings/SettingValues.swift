import Foundation
import PrismCore
import PrismShared

/// All settings by their paths in the schema.
nonisolated struct Values: @unchecked Sendable {
    private var root: [String: Any]

    init(_ json: String?) {
        root = json.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] } ?? [:]
    }

    subscript(path: String) -> Any? {
        path.split(separator: ".").reduce(root as Any?) { ($0 as? [String: Any])?[String($1)] }
    }

    func flag(_ path: String) -> Bool { self[path] as? Bool ?? false }
    func number(_ path: String) -> Double { (self[path] as? NSNumber)?.doubleValue ?? 0 }
    func text(_ path: String) -> String { self[path] as? String ?? "" }
    func texts(_ path: String) -> [String] { (self[path] as? [Any])?.compactMap { $0 as? String } ?? [] }
    func numbers(_ path: String) -> [Double] { (self[path] as? [Any])?.compactMap { ($0 as? NSNumber)?.doubleValue } ?? [] }

    /// The value is the same as this JSON; 1.0 and 1 are.
    func has(_ path: String, _ json: String) -> Bool {
        guard let mine = self[path] as? NSObject, let other = Self.value(json) as? NSObject else { return false }
        return mine.isEqual(other)
    }

    /// The row is there with these values.
    func shows(_ row: SettingsRow) -> Bool {
        // The limit itself only while there is one.
        if row.path == "downloads.speedLimit", !flag("downloads.speedLimiterEnabled") { return false }
        guard let when = row.showIf else { return true }
        return when.anyOf.contains { has(when.path, $0) }
    }

    /// As it will be once the core has written it.
    func with(_ path: String, _ json: String) -> Values {
        guard let value = Self.value(json) else { return self }
        var copy = self
        copy.root = Self.put(value, at: path.split(separator: ".").map(String.init)[...], into: root)
        return copy
    }

    private static func put(_ value: Any, at path: ArraySlice<String>, into map: [String: Any]) -> [String: Any] {
        guard let first = path.first else { return map }
        var map = map
        map[first] = path.count == 1 ? value : put(value, at: path.dropFirst(), into: map[first] as? [String: Any] ?? [:])
        return map
    }

    /// Any JSON, also a bare word or a number.
    private static func value(_ json: String) -> Any? {
        (try? JSONSerialization.jsonObject(with: Data("[\(json)]".utf8)) as? [Any])?.first
    }
}

extension SettingValue {
    nonisolated static func list(_ all: [String]) -> SettingValue { .json("[" + all.map { SettingValue.text($0).json }.joined(separator: ",") + "]") }
    nonisolated static func list(_ all: [Double]) -> SettingValue { .json("[" + all.map { SettingValue.number($0).json }.joined(separator: ",") + "]") }
}

/// The schema names some things only by an ID; this is all of them the app knows. A test walks
/// through the schema and fails on one that isn't here.
nonisolated enum SettingAction: String, CaseIterable, Sendable {
    case batteryExemption, clearBrowsing, clearWatchHistory, clearSearchHistory, importTube, exportTube
    case exportList, importList, exportSettings, importSettings, welcome

    /// Takes something away, so it asks first.
    var clears: Bool { self == .clearBrowsing || self == .clearWatchHistory || self == .clearSearchHistory }

    var icon: String {
        switch self {
        case .batteryExemption: "battery"
        case .clearBrowsing, .clearWatchHistory, .clearSearchHistory: "trash"
        case .importTube, .importList, .importSettings: "import"
        case .exportTube, .exportList, .exportSettings: "upload"
        case .welcome: "prism"
        }
    }
}

nonisolated enum SettingScreen: String, CaseIterable, Sendable {
    case storage, queues, categories, models, scheduler, diagnostics, statistics, licences

    var icon: String {
        switch self {
        case .storage: "hard-drive"
        case .queues: "queue"
        case .categories: "all"
        case .models: "model"
        case .scheduler: "scheduler"
        case .diagnostics: "activity"
        case .statistics: "stats"
        case .licences: "documents"
        }
    }

    var title: String {
        switch self {
        case .storage: t("Storage")
        case .queues: t("Queues")
        case .categories: t("Categories")
        case .models: t("Download a model")
        case .scheduler: t("Scheduler")
        case .diagnostics: t("Diagnostics")
        case .statistics: t("Statistics")
        case .licences: t("Licences")
        }
    }
}

nonisolated enum SettingInfo: String, CaseIterable, Sendable {
    case ytdlp, ffmpeg, version
}

/// Finds settings by their name, hint and part, in the user's language and in English, without
/// accents: "cesky" finds "Česky".
nonisolated struct SettingsSearch: Sendable {
    struct Hit: Identifiable, Sendable {
        var section: SettingsSection
        var rows: [SettingsRow]
        var id: String { section.id }
    }

    let sections: [SettingsSection]

    static func plain(_ text: String) -> String {
        text.folding(options: [.diacriticInsensitive, .caseInsensitive, .widthInsensitive], locale: Locale(identifier: "en"))
            .replacingOccurrences(of: "\u{2011}", with: "-").replacingOccurrences(of: "\u{A0}", with: " ")
    }

    func find(_ text: String) -> [Hit] {
        let words = Self.plain(text).split(whereSeparator: \.isWhitespace).map(String.init)
        guard !words.isEmpty else { return [] }
        func has(_ place: String) -> Bool { words.allSatisfy { place.contains($0) } }
        return sections.compactMap { section in
            let name = Self.names(section.title)
            var rows: [SettingsRow] = []
            for group in section.groups {
                let around = name + " " + Self.names(group.title)
                for row in group.rows {
                    let own = Self.names(row.title) + " " + Self.names(row.hint)
                    // Something of the row itself has to fit; the rest can be its part's name.
                    if words.contains(where: { own.contains($0) }), has(own + " " + around) { rows.append(row) }
                }
            }
            if rows.isEmpty, has(name) { rows = section.groups.flatMap(\.rows).filter { !$0.advanced } }
            return rows.isEmpty ? nil : Hit(section: section, rows: rows)
        }
    }

    private static func names(_ key: String?) -> String {
        guard let key, !key.isEmpty else { return "" }
        return plain(t(key: key)) + " " + plain(key)
    }
}

/// How numbers of the settings are written.
nonisolated enum SettingText {
    /// "100 MB", "15 s", "8".
    static func number(_ v: Double, unit: String?) -> String {
        let n = Format.number(v, digits: v == v.rounded() ? 0 : 2)
        return unit.map { $0.isEmpty ? n : n + "\u{A0}" + $0 } ?? n
    }

    /// A speed limit; 0 is none.
    static func rate(_ bytes: Double) -> String { bytes > 0 ? Format.speed(UInt64(bytes)) : t("No limit") }

    /// What somebody typed as a number; both decimal marks.
    static func parse(_ text: String) -> Double? {
        let s = text.replacingOccurrences(of: ",", with: ".").filter { !$0.isWhitespace && $0 != "\u{A0}" }
        guard !s.isEmpty, s.allSatisfy({ $0.isASCII && ($0.isNumber || $0 == ".") }), let v = Double(s), v.isFinite else { return nil }
        return v
    }

    /// The nearest value the setting can have. Typed numbers don't have to be a multiple of the
    /// step; it's only for the buttons.
    static func fit(_ v: Double, _ range: ClosedRange<Double>) -> Double { min(range.upperBound, max(range.lowerBound, v.rounded())) }

    /// Up or down by one step, onto its multiples: 0 and 1 are both followed by 5.
    static func step(_ v: Double, by step: Double, up: Bool, _ range: ClosedRange<Double>) -> Double {
        let step = max(step, 1)
        let next = up ? (v / step).rounded(.down) * step + step : (v / step).rounded(.up) * step - step
        return min(range.upperBound, max(range.lowerBound, next))
    }

    /// Several entries typed or pasted at once.
    static func entries(_ text: String, secret: Bool) -> [String] {
        // A password can have spaces and commas in it.
        let parts = secret ? text.split(separator: "\n") : text.split { $0.isWhitespace || $0 == "," || $0 == ";" }
        return parts.map(String.init).filter { !$0.isEmpty }
    }
}
