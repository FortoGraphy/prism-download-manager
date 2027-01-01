import Foundation
import Observation

/// The language of the app. The keys are the English texts themselves (as in
/// `app/src/lib/i18n.ts`), so a text a language doesn't have shows in English.
///
/// `t("Pause all")` in a view follows a change of the language by itself.
public final class Language: Observable, @unchecked Sendable {
    public static let shared = Language()

    /// Languages this app has complete texts for.
    public static let known = ["en", "cs", "es", "id", "zh"]

    private struct State {
        var code = "en"
        var texts: [String: Entry] = [:]
        /// Only plural forms: a plain English text is its own key.
        var english: [String: Entry] = [:]
    }

    enum Entry {
        case text(String)
        case forms([String: String])
    }

    private let registrar = ObservationRegistrar()
    private let state = Locked(State())

    private init() {
        let code = Self.resolve("")
        state.withLock {
            $0.english = Self.load("en")
            $0.code = code
            $0.texts = code == "en" ? $0.english : Self.load(code)
        }
    }

    /// One of `known`. "zh" is the simplified script.
    public var code: String {
        registrar.access(self, keyPath: \.code)
        return state.withLock { $0.code }
    }

    public var locale: Locale { Locale(identifier: code) }

    /// "" = the system's language.
    public func use(_ setting: String) {
        let next = Self.resolve(setting)
        guard next != state.withLock({ $0.code }) else { return }
        let texts = Self.load(next)
        registrar.withMutation(of: self, keyPath: \.code) {
            state.withLock {
                $0.code = next
                $0.texts = texts
            }
        }
    }

    public static func resolve(_ setting: String, preferred: [String] = Locale.preferredLanguages) -> String {
        func find(_ code: String) -> String? {
            let parts = code.lowercased().split(whereSeparator: { $0 == "-" || $0 == "_" }).map(String.init), base = parts.first ?? ""
            switch base {
            // Slovak readers get Czech rather than English.
            case "sk": return "cs"
            // Its old code.
            case "in": return "id"
            // The traditional script has other characters, and Prism has no texts in it here yet.
            case "zh" where !parts.contains("hans") && parts.contains { ["hant", "tw", "hk", "mo"].contains($0) }: return nil
            default: return known.contains(base) ? base : nil
            }
        }
        if !setting.isEmpty { return find(setting) ?? "en" }
        return preferred.lazy.compactMap(find).first ?? "en"
    }

    public func has(_ key: String) -> Bool { state.withLock { $0.texts[key] != nil } }

    func text(_ key: String, _ args: KeyValuePairs<String, any CustomStringConvertible>) -> String {
        registrar.access(self, keyPath: \.code)
        let count = args.first { $0.key == "count" }.flatMap { Double($0.value.description) }
        let found = state.withLock { s -> String in
            switch s.texts[key] ?? s.english[key] {
            case .text(let text): return text
            case .forms(let forms):
                return forms[Self.plural(count ?? 0, s.code)] ?? forms["other"] ?? key
            case nil: return key
            }
        }
        // Before the values are in it: a name of the user's or of a file stays as it is.
        let shown = Self.typeset(found)
        return args.isEmpty ? shown : Self.fill(shown, args)
    }

    /// The desktop app's texts have the apostrophe of printed text, ours the one of a keyboard.
    static func typeset(_ text: String) -> String { text.utf8.contains(0x27) ? text.replacingOccurrences(of: "'", with: "’") : text }

    /// `{name}` → its value. One pass, so a file named "{size}" stays what it is.
    static func fill(_ text: String, _ args: KeyValuePairs<String, any CustomStringConvertible>) -> String {
        guard text.contains("{") else { return text }
        var out = ""
        var rest = Substring(text)
        while let open = rest.firstIndex(of: "{") {
            out += rest[..<open]
            guard let close = rest[open...].firstIndex(of: "}") else {
                out += rest[open...]
                return out
            }
            let name = rest[rest.index(after: open)..<close]
            if let value = args.first(where: { $0.key == name })?.value {
                out += value.description
            } else {
                out += rest[open...close]
            }
            rest = rest[rest.index(after: close)...]
        }
        return out + rest
    }

    /// CLDR plural rules of the languages above.
    static func plural(_ n: Double, _ code: String) -> String {
        guard n == n.rounded() else { return code == "cs" ? "many" : "other" }
        switch code {
        case "cs": return n == 1 ? "one" : (2...4).contains(n) ? "few" : "other"
        case "id", "zh": return "other"
        default: return n == 1 ? "one" : "other"
        }
    }

    private static func load(_ code: String) -> [String: Entry] {
        let folder = AppFiles.isExtension ? "ExtensionTexts" : "Texts"
        guard let url = AppFiles.url("\(folder)/\(code).json"),
              let data = try? Data(contentsOf: url),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return [:] }
        return json.compactMapValues { v in
            if let s = v as? String { return .text(s) }
            return (v as? [String: String]).map(Entry.forms)
        }
    }
}

/// The text for `key` in the current language: `t("{count} files", ["count": 3])`.
///
/// The key must be a plain string literal: `tools/gen.py` looks for it in the Czech catalog and
/// fails the build when it isn't there. For a key held in a variable use `t(key: …)` and mark
/// the literal with `tk("…")` where it is written.
public func t(_ key: String, _ args: KeyValuePairs<String, any CustomStringConvertible> = [:]) -> String {
    Language.shared.text(key, args)
}

/// The text for a key that came from somewhere else (`tk`, the core).
public func t(key: String, _ args: KeyValuePairs<String, any CustomStringConvertible> = [:]) -> String {
    Language.shared.text(key, args)
}

/// Marks a text for translation where it is written; show it with `t(key:)`.
public func tk(_ key: String) -> String { key }
