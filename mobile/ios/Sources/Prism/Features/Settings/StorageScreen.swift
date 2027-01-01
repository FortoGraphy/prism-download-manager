import PrismCore
import PrismShared
import SwiftUI

/// How much room Prism takes, and what of it can go.
struct StorageScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme
    @State private var again = 0
    @State private var ask: Confirmation?
    /// The tab this screen stands in. It stays there while another one is shown.
    @State private var here: Navigation.Tab?

    var body: some View {
        SettingsFrame {
            Loading(id: "\(again) \(FileBin.shared.rounds)", slow: true) {
                guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
                return try await core.storage()
            } content: { all in
                let s = all.without(FileBin.shared.files)
                overview(s)
                SettingTitle(t("Downloaded files"))
                files(s)
                SettingTitle(t("Can be cleared"))
                clearing(s)
            }
        }
        .refreshable { again += 1 }
        .onAppear { here = nav.tab }
        // Meanwhile something was downloaded or deleted elsewhere.
        .onChange(of: nav.tab) { _, now in if now == here { again += 1 } }
        .confirmation($ask)
    }

    private struct Part: Identifiable {
        var id: String
        var name: String
        var icon: String
        var bytes: UInt64
        var color: Color
        var detail: String?
    }

    private func parts(_ s: Storage) -> [Part] {
        s.categories.filter { $0.bytes > 0 }.map { c in
            let own = store.category(c.category)
            return Part(
                id: c.category, name: own.map { displayName($0.name) } ?? t("Other"), icon: own.map(CategoryIcon.of) ?? "other", bytes: c.bytes,
                color: CategoryIcon.color(c.category, theme), detail: t("{count} files", ["count": c.files])
            )
        }
    }

    private func overview(_ s: Storage) -> some View {
        let parts = parts(s)
        let all = max(1, s.usedByPrism + s.free)
        return Card {
            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(t("Prism takes")).type(.caption).foregroundStyle(theme.text2)
                        Text(Format.bytes(s.usedByPrism)).type(.title, digits: true)
                    }
                    Spacer(minLength: 0)
                    VStack(alignment: .trailing, spacing: 2) {
                        Text(t("Free space")).type(.caption).foregroundStyle(theme.text2)
                        Text(Format.bytes(s.free)).type(.title2, digits: true)
                    }
                }
                .accessibilityElement(children: .combine)
                GeometryReader { g in
                    HStack(spacing: 2) {
                        ForEach(parts) { p in
                            Capsule().fill(p.color).frame(width: max(5, (g.size.width - 40) * Double(p.bytes) / Double(all)))
                        }
                        if s.unfinished > 0 { Capsule().fill(theme.text3).frame(width: max(5, (g.size.width - 40) * Double(s.unfinished) / Double(all))) }
                        Capsule().fill(theme.track)
                    }
                }
                .frame(height: 12)
                .accessibilityHidden(true)
            }
        }
    }

    @ViewBuilder private func files(_ s: Storage) -> some View {
        let parts = parts(s)
        Card(padding: 0) {
            VStack(spacing: 0) {
                if parts.isEmpty {
                    Text(t("Nothing downloaded yet.")).type(.body).foregroundStyle(theme.text2).frame(maxWidth: .infinity, alignment: .leading).padding(16)
                }
                ForEach(parts) { p in
                    if p.id != parts.first?.id { SettingRule() }
                    ListRow(p.name, detail: p.detail, icon: p.icon, tint: p.color, action: { files(of: p.id) }) { size(p.bytes) }
                        .padding(.horizontal, 16)
                }
                if s.unfinished > 0 {
                    if !parts.isEmpty { SettingRule() }
                    ListRow(t("Unfinished downloads"), detail: t("Goes away when they finish or you delete them."), icon: "unfinished", tint: theme.text3, action: { nav.go(.downloads); Home.shared.openAll(nav, filter: .unfinished) }) { size(s.unfinished) }
                    .padding(.horizontal, 16)
                }
            }
        }
    }

    /// How much it is, and that it leads there.
    private func size(_ bytes: UInt64) -> some View {
        HStack(spacing: 8) {
            Text(Format.bytes(bytes)).type(.label, digits: true).foregroundStyle(theme.text2)
            Chevron()
        }
    }

    /// The files of a category, and only those.
    private func files(of category: String) {
        Shelf.shared.stop()
        nav.go(.files)
        // This screen itself may stand over the files.
        nav.paths[.files] = [.files("category:" + category)]
    }

    private func clearing(_ s: Storage) -> some View {
        Card(padding: 0) {
            VStack(spacing: 0) {
                row(t("Trash"), s.trash, t("Files of the downloads you deleted."), icon: "trash", button: t("Empty")) {
                    ask = Confirmation(title: t("Empty the trash?"), text: t("The files in it are deleted for good. This can't be undone."), button: t("Empty trash")) { _ in
                        if await actions.attempt({ try await store.core?.emptyTrash() }) { again += 1 }
                    }
                }
                SettingRule()
                row(t("Cache"), s.cache, t("Pictures of videos and pages. They come again when they are needed."), icon: "images", button: t("Clear")) {
                    if await actions.attempt({ try await store.core?.clearCache() }) { again += 1 }
                }
            }
        }
    }

    private func row(_ name: String, _ bytes: UInt64, _ text: String, icon: String, button: String, action: @escaping () async -> Void) -> some View {
        ListRow(name, detail: Format.line(Format.bytes(bytes), text), icon: icon) {
            ActionButton(button, kind: .secondary, small: true, action: action).disabled(bytes == 0).accessibilityLabel("\(button): \(name)")
        }
        .padding(.horizontal, 16)
    }
}
