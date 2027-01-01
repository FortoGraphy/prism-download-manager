import PrismCore
import PrismShared
import SwiftUI

/// A model from Hugging Face: one of its versions, or single files.
@Observable
final class ModelForm: Identifiable {
    let source: String
    private(set) var model: Model?
    private(set) var tree: FileTree?
    private(set) var problem: Problem?
    private(set) var variant: String?
    var picked: Set<UInt32> = []
    var files = false

    init(source: String) { self.source = source }

    func open(_ store: PrismStore) async {
        guard model == nil else { return }
        problem = nil
        let source = source
        do {
            let m = try await store.ready().modelOpen(input: source)
            guard !Task.isCancelled else { return }
            tree = FileTree(m.files.enumerated().map { .init(id: UInt32($0), path: $1.path, size: $1.size, icon: "file", tint: "type-other") })
            model = m
            variant = m.variant
            pick(m.files.filter(\.suggested).map(\.path))
            files = m.variants.isEmpty
        } catch {
            if !Task.isCancelled, !(error is CancellationError) { problem = Problem(error) }
        }
    }

    private func pick(_ paths: [String]) {
        let want = Set(paths)
        picked = Set((model?.files ?? []).enumerated().filter { want.contains($0.element.path) && !$0.element.onDisk }.map { UInt32($0.offset) })
    }

    /// A version with what every version needs beside it.
    func take(_ v: ModelVariant) {
        variant = v.label
        pick(v.files + (model?.extras ?? []))
    }

    /// Bytes of the picked files.
    var size: UInt64 { tree?.size(of: picked) ?? 0 }

    func add(_ data: MobileAnswer, _ store: PrismStore) async throws -> Int {
        guard let m = model else { throw problem ?? Problem(tk("Something went wrong")) }
        let paths = m.files.enumerated().filter { picked.contains(UInt32($0.offset)) }.map(\.element.path)
        guard !paths.isEmpty else { throw Problem(tk("Pick at least one file.")) }
        return Int(try await store.ready().modelDownload(model: m, paths: paths, overMobile: data == .over, wifiOnly: data == .wait ? true : nil))
    }
}

struct ModelFormView: View {
    @Bindable var form: ModelForm
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let m = form.model {
                HStack(spacing: 14) {
                    IconTile("model", tint: theme.type("type-program"))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(m.id).type(.strong).lineLimit(3)
                        Text(Format.line("Hugging Face", m.downloads.map(popular))).type(.caption, digits: true).foregroundStyle(theme.text2)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .accessibilityElement(children: .combine)
                if m.gated {
                    Note(icon: "lock", tone: .warning, text: t("This model is gated: accept its terms on its Hugging Face page, then add an access token so Prism can download it."))
                    HStack(spacing: 10) {
                        ActionButton(t("Open the page"), icon: "globe", kind: .secondary, small: true) {
                            nav.closed()
                            nav.openPage(m.pageUrl)
                        }
                        ActionButton(t("Settings"), icon: "settings", kind: .secondary, small: true) {
                            nav.closed()
                            nav.open(settings: "advanced")
                        }
                    }
                }
                if !m.variants.isEmpty { versions(m) }
                if let tree = form.tree {
                    Fold(title: t("Files"), need: form.size, open: $form.files) {
                        PickedLine(picked: form.picked.count, of: m.files.count, size: form.size) {
                            form.picked = form.picked.count == m.files.count ? [] : Set((0..<m.files.count).map { UInt32($0) })
                        }
                        FileTreeView(tree: tree, picked: $form.picked)
                    }
                }
                Text(t("The files go to the Hugging Face queue")).type(.caption).foregroundStyle(theme.text2)
            } else if let p = form.problem {
                ProblemState(problem: p) { _ in await form.open(store) }
            } else {
                SkeletonRows(count: 4)
            }
        }
        .task { await form.open(store) }
    }

    private func versions(_ m: Model) -> some View {
        Card(padding: 0) {
            LazyVStack(spacing: 0) { ForEach(m.variants, id: \.label) { version($0, m) } }
                .padding(.horizontal, 16).padding(.vertical, 4)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(t("Version"))
    }

    private func version(_ v: ModelVariant, _ m: Model) -> some View {
        let on = form.variant == v.label
        return VStack(spacing: 0) {
            if v.label != m.variants.first?.label { InsetLine(from: 0) }
            Button { form.take(v) } label: {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(v.label).type(on ? .strong : .body)
                        if v.label == m.variant { Text(t("Recommended: a good balance of size and quality")).type(.caption).foregroundStyle(theme.text2) }
                    }
                    Spacer(minLength: 8)
                    Text(Format.bytes(v.size)).type(.label, digits: true).foregroundStyle(m.freeSpace.map { $0 < v.size } ?? false ? theme.danger : theme.text2)
                    Icon("check", size: 20).foregroundStyle(theme.accent).opacity(on ? 1 : 0)
                }
                .frame(minHeight: 50)
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
        }
    }
}

/// "downloaded 38.7K×"
private func popular(_ n: UInt64) -> String {
    t("downloaded {count}×", ["count": Int(clamping: n).formatted(.number.notation(.compactName).locale(Language.shared.locale))])
}

/// Finding a model by a name.
struct ModelSearch: View {
    let pick: (String) -> Void
    @State private var text = ""
    @State private var hits: [ModelHit]?
    @State private var problem: Problem?
    @State private var searching = false
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            SearchField(t("Model name or link"), text: $text).accessibilityIdentifier("model.search")
            if let problem {
                ProblemState(problem: problem) { _ in await find() }
            } else if let hits {
                if text.isEmpty { SectionHeader(t("Trending on Hugging Face")) }
                if hits.isEmpty { EmptyState(t("Hugging Face has no model with this name.")) }
                LazyVStack(spacing: 0) {
                    ForEach(hits, id: \.id) { h in
                        ListRow(
                            h.id, detail: Format.line(h.downloads.map(popular), h.gated ? t("Needs a token") : nil),
                            icon: "model", tint: theme.type("type-program"), action: { pick(h.id) }
                        ) { Chevron() }
                    }
                }
                .opacity(searching ? 0.5 : 1)
            } else {
                SkeletonRows(count: 4)
            }
        }
        .task(id: text) {
            // Not with every letter.
            if hits != nil { try? await Task.sleep(for: .milliseconds(450)) }
            if !Task.isCancelled { await find() }
        }
    }

    private func find() async {
        let query = text.trimmingCharacters(in: .whitespacesAndNewlines)
        // A link or a whole name needs no search.
        if query.contains("huggingface.co/") { return pick(query) }
        searching = true
        defer { searching = false }
        do {
            let found = try await store.ready().modelSearch(query: query)
            guard !Task.isCancelled else { return }
            hits = found
            problem = nil
        } catch {
            if !Task.isCancelled, !(error is CancellationError) { problem = Problem(error) }
        }
    }
}
