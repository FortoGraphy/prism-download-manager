import PrismCore
import PrismShared
import SwiftUI

/// The parts of others in Prism, from mobile/licences.json.
nonisolated struct Licences: Decodable, Sendable {
    struct Part: Decodable, Sendable, Identifiable {
        var name: String
        var version: String
        var licence: String
        var url: String
        /// "ios", "android".
        var platforms: [String]
        /// "program", "library", "font", "crate".
        var kind: String
        /// The key of its licence in `texts`.
        var text: String
        /// What has to be said with it, like how it was built.
        var note: String?
        var id: String { [kind, name, version].joined(separator: "/") }
    }

    var parts: [Part]
    /// Whole texts of licences; many parts have the same one.
    var texts: [String: String]

    static func read() throws -> Licences {
        guard let url = AppFiles.url("licences.json") else { throw Problem(tk("The list of licences can't be read.")) }
        var all = try JSONDecoder().decode(Licences.self, from: Data(contentsOf: url))
        all.parts.removeAll { !$0.platforms.contains("ios") }
        return all
    }

    static let kinds = ["program", "library", "font", "crate"]

    static func title(_ kind: String) -> String {
        switch kind {
        case "program": t("Programs")
        case "library": t("Libraries")
        case "font": t("Fonts")
        default: t("Rust libraries")
        }
    }
}

struct LicencesScreen: View {
    @Environment(\.theme) private var theme
    @SceneStorage("licences.search") private var search = ""
    @State private var open: Licences.Part?

    var body: some View {
        SettingsFrame {
            Text(t("Prism is open source under the MIT licence. It stands on the work of all these people.")).type(.body).foregroundStyle(theme.text2).padding(.bottom, 14)
            Loading(id: 0) { try await Task.detached(priority: .userInitiated) { try Licences.read() }.value } content: { all in
                SearchField(t("Search"), text: $search)
                let found = SettingsSearch.plain(search)
                let parts = found.isEmpty ? all.parts : all.parts.filter { SettingsSearch.plain($0.name + " " + $0.licence).contains(found) }
                if parts.isEmpty { EmptyState(t("Nothing found"), text: t("Try another word.")) }
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(Licences.kinds, id: \.self) { g in
                        let some = parts.filter { $0.kind == g }
                        if !some.isEmpty {
                            SettingTitle(Licences.title(g))
                            ForEach(some) { p in
                                if p.id != some.first?.id { Hairline() }
                                Button { open = p } label: {
                                    HStack(spacing: 12) {
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(Format.line(p.name, p.version.isEmpty ? nil : p.version)).type(.strong).multilineTextAlignment(.leading)
                                            Text(p.licence).type(.caption).foregroundStyle(theme.text2).multilineTextAlignment(.leading)
                                        }
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                        Chevron()
                                    }
                                    .frame(minHeight: 54)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(PressStyle(scale: 0.99))
                                .accessibilityElement(children: .combine)
                            }
                        }
                    }
                }
                .sheet(item: $open) { LicencePanel(part: $0, texts: all.texts) }
            }
        }
    }
}

private struct LicencePanel: View {
    let part: Licences.Part
    let texts: [String: String]
    @Environment(\.openURL) private var openURL
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(part.name, height: .tall) {
            Text(Format.line(part.version.isEmpty ? nil : part.version, part.licence)).type(.body).foregroundStyle(theme.text2)
            if let url = URL(string: part.url) { ActionButton(t("Website"), icon: "external", kind: .secondary, small: true) { openURL(url) } }
            if let n = part.note { Text(n).type(.body).selectable() }
            if let text = texts[part.text] {
                // A long text in pieces, so opening it doesn't wait for all of it.
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(Array(text.components(separatedBy: "\n\n").enumerated()), id: \.offset) { _, p in Text(p).type(.mono).foregroundStyle(theme.text2).selectable() }
                }
            }
        }
    }
}
