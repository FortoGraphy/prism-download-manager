import PrismCore
import PrismShared
import SwiftUI

/// Icons a category can have; the same as on the PC (CATEGORY_ICON_CHOICES in present.ts).
nonisolated enum CategoryIcon {
    static let choices = [
        "custom-folder", "video", "music", "images", "documents", "file-pdf", "compressed", "programs", "file-exe", "disk-image", "file-code", "file-font",
        "torrent", "model", "subtitle", "hard-drive", "globe", "star", "tag", "other",
    ]
    private static let names = [
        "custom-folder": tk("Folder"), "video": tk("Video"), "music": tk("Music"), "images": tk("Images"), "documents": tk("Documents"), "file-pdf": tk("PDF"),
        "compressed": tk("Compressed"), "programs": tk("Programs"), "file-exe": tk("Installer"), "disk-image": tk("Disc image"), "file-code": tk("Code"),
        "file-font": tk("Font"), "torrent": tk("Torrent"), "model": tk("AI model"), "subtitle": tk("Subtitles"), "hard-drive": tk("Drive"), "globe": tk("Web"),
        "star": tk("Star"), "tag": tk("Tag"), "other": tk("Other"),
    ]
    /// What a screen reader says.
    static func name(_ icon: String) -> String { t(key: names[icon] ?? icon) }

    private static let builtIn: Set = ["video", "music", "documents", "programs", "compressed", "images", "other"]

    /// The one picked for it, else its built-in one, else a folder. The core keeps built-in
    /// categories' icons as "cat-…", which isn't a pick.
    static func of(_ c: PrismCore.Category) -> String {
        if c.icon != "custom-folder", choices.contains(c.icon) { return c.icon }
        return builtIn.contains(c.id) ? c.id : "custom-folder"
    }

    /// The colour files of this kind have everywhere in Prism.
    @MainActor static func color(_ id: String, _ theme: Theme) -> Color {
        let types = ["video": "type-video", "music": "type-audio", "images": "type-image", "documents": "type-document", "programs": "type-program", "compressed": "type-archive"]
        return types[id].map { theme.type($0) } ?? (id == "other" ? theme.text2 : theme.accent)
    }
}

/// Where new downloads belong by their extension.
struct CategoriesScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme
    @State private var open: Edited?

    private struct Edited: Identifiable {
        var category: PrismCore.Category?
        var id: String { category?.id ?? "new" }
    }

    var body: some View {
        let all = store.openCategories
        SettingsFrame {
            Text(t("Prism sorts downloads by the file's type. Each category can have its own folder.")).type(.body).foregroundStyle(theme.text2).padding(.bottom, 14)
            Card(padding: 0) {
                VStack(spacing: 0) {
                    ForEach(all, id: \.id) { c in
                        if c.id != all.first?.id { SettingRule() }
                        ListRow(displayName(c.name), detail: about(c), icon: CategoryIcon.of(c), tint: CategoryIcon.color(c.id, theme)) { open = Edited(category: c) }.padding(.horizontal, 16)
                            .accessibilityIdentifier("category.\(c.id)")
                    }
                }
            }
            ActionButton(t("New category"), icon: "plus", kind: .secondary, wide: true) { open = Edited() }.padding(.top, 14)
        }
        .sheet(item: $open) { CategoryEditor(category: $0.category, count: store.categories.count) }
    }

    private func about(_ c: PrismCore.Category) -> String {
        let some = c.extensions.prefix(10).joined(separator: " ") + (c.extensions.count > 10 ? " …" : "")
        let line = Format.line(some, c.saveDir.map { FolderTree.downloads.title($0) })
        return line.isEmpty ? t("No extensions") : line
    }
}

private struct CategoryEditor: View {
    let category: PrismCore.Category?
    let count: Int
    @State private var name: String
    @State private var icon: String
    @State private var extensions: [String]
    @State private var folder: String?
    @State private var typed = ""
    @State private var choosing = false
    @State private var problem: Problem?
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    init(category: PrismCore.Category?, count: Int) {
        (self.category, self.count) = (category, count)
        _name = State(initialValue: category.map { displayName($0.name) } ?? "")
        _icon = State(initialValue: category.map(CategoryIcon.of) ?? "custom-folder")
        _extensions = State(initialValue: category?.extensions ?? [])
        _folder = State(initialValue: category?.saveDir.flatMap { $0.isEmpty ? nil : $0 })
    }

    private var draft: PrismCore.Category {
        var c = category ?? PrismCore.Category(id: "", name: "", icon: "custom-folder", extensions: [], saveDir: nil, builtin: false, position: Int64(count))
        // A built-in category that wasn't renamed keeps the core's name, and with it the
        // translation; the same with its icon.
        let typed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if c.name.isEmpty || typed != displayName(c.name) { c.name = typed }
        if category == nil || icon != CategoryIcon.of(c) { c.icon = icon }
        c.extensions = extensions
        c.saveDir = folder
        return c
    }

    private var changed: Bool { !typed.isEmpty || (category.map { $0 != draft } ?? (!name.isEmpty || !extensions.isEmpty)) }

    var body: some View {
        Panel(category == nil ? t("New category") : t("Edit category"), height: .tall, keep: changed) {
            Field(t("Category name"), prompt: t("e.g. Fonts"), text: $name, problem: problem.map { t($0.text) }).onChange(of: name) { problem = nil }
            VStack(alignment: .leading, spacing: 8) {
                Text(t("Icon")).type(.strong)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 48), spacing: 6)], spacing: 6) {
                    ForEach(CategoryIcon.choices, id: \.self) { n in
                        let on = icon == n
                        Button { icon = n } label: {
                            Icon(n, size: 22, grows: false)
                                .foregroundStyle(on ? theme.accent : theme.text2)
                                .frame(maxWidth: .infinity, minHeight: 48)
                                .background(on ? theme.selected : theme.control, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
                                .overlay { if on { RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(theme.accent, lineWidth: 1.5) } }
                        }
                        .buttonStyle(PressStyle())
                        .accessibilityLabel(CategoryIcon.name(n))
                        .accessibilityAddTraits(on ? .isSelected : [])
                    }
                }
            }
            VStack(alignment: .leading, spacing: 8) {
                SettingName(title: t("File extensions"), hint: t("Separated by spaces. New downloads with these extensions go to this category."))
                HStack(alignment: .top, spacing: 8) {
                    Field(t("File extensions"), prompt: "ttf otf", text: $typed, plain: true) { add() }
                    IconButton("plus", t("Add")) { add() }.padding(.top, 3).disabled(typed.isEmpty)
                }
                FlowRow {
                    ForEach(extensions, id: \.self) { e in Tag(text: e) { extensions.removeAll { $0 == e } } }
                }
            }
            HStack(spacing: 4) {
                GoRow(title: t("Save folder"), value: folder.map { FolderTree.downloads.title($0) } ?? t("By its name")) { choosing = true }
                if folder != nil { IconButton("x-circle", t("Clear"), kind: .bare, size: 19) { folder = nil } }
            }
            if let category, !category.builtin {
                ActionButton(t("Delete category"), icon: "trash", kind: .danger, wide: true) {
                    // Its downloads move to Other and files stay where they are: nothing to ask about.
                    dismiss.forSure()
                    Cleared.shared.clear(.category(category.id), t("Deleted: {name}", ["name": displayName(category.name)]), actions.notices) { [store] in
                        _ = try await store.run { try $0.deleteCategory(id: category.id) }
                    }
                }
            }
        } footer: {
            ActionButton(category == nil ? t("Create category") : t("Save"), wide: true) { await save() }.disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
        }
        .sheet(isPresented: $choosing) {
            FolderPanel(title: t("Save folder"), now: folder) { path in
                folder = path
                return true
            }
        }
    }

    private func add() {
        let new = Self.extensions(typed)
        extensions += new.filter { !extensions.contains($0) }
        typed = ""
    }

    /// ".TTF, otf" → ttf, otf.
    static func extensions(_ text: String) -> [String] {
        var out: [String] = []
        for e in SettingText.entries(text, secret: false).map({ String($0.drop { $0 == "." || $0 == "*" }).lowercased() }) where !e.isEmpty && !out.contains(e) { out.append(e) }
        return out
    }

    private func save() async {
        add()
        let c = draft
        do {
            _ = try await store.run { try $0.saveCategory(category: c) }
            dismiss()
        } catch { problem = Problem(error) }
    }
}
