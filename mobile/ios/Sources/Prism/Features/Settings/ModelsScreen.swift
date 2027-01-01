import PrismCore
import PrismShared
import SwiftUI

/// Finding a model on Hugging Face.
struct ModelsScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme
    @SceneStorage("models.search") private var text = ""
    @State private var asked = ""
    @State private var open: Opened?

    private struct Opened: Identifiable { var id: String }

    /// "owner/name" or a link opens at once; anything else is searched for.
    static func isModel(_ text: String) -> Bool {
        let s = text.trimmingCharacters(in: .whitespaces)
        if s.contains("://") { return s.contains("huggingface.co/") || s.contains("hf.co/") || s.contains("hf-mirror.com/") }
        let parts = s.split(separator: "/", omittingEmptySubsequences: false)
        return parts.count == 2 && parts.allSatisfy { !$0.isEmpty && $0.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "-_.".contains($0)) } }
    }

    var body: some View {
        SettingsFrame {
            SearchField(t("Model name, link or search"), text: $text).accessibilityIdentifier("models.search").padding(.bottom, 4)
            if Self.isModel(text) {
                Card(padding: 0) { ListRow(text.trimmingCharacters(in: .whitespaces), detail: t("Open this model"), icon: "model") { open = Opened(id: text) }.padding(.horizontal, 16) }.padding(.top, 14)
            } else {
                if asked.isEmpty { SectionHeader(t("Trending on Hugging Face")) } else { Color.clear.frame(height: 14) }
                Loading(id: asked) {
                    guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
                    let query = asked
                    return try await Limit.seconds(30) { try await core.modelSearch(query: query) }
                } content: { hits in
                    if hits.isEmpty { EmptyState(t("No models found."), text: t("Try another word.")) } else { list(hits) }
                }
            }
        }
        // Typing settles first; the server isn't asked for every letter.
        .task(id: text) {
            let new = text.trimmingCharacters(in: .whitespaces)
            guard new != asked, !Self.isModel(new) else { return }
            try? await Task.sleep(for: .milliseconds(450))
            if !Task.isCancelled { asked = new }
        }
        .sheet(item: $open) { ModelPanel(source: $0.id) }
    }

    private func list(_ hits: [ModelHit]) -> some View {
        Card(padding: 0) {
            LazyVStack(spacing: 0) {
                ForEach(hits, id: \.id) { h in
                    if h.id != hits.first?.id { SettingRule() }
                    ListRow(h.id, detail: Format.line(h.task, h.gguf ? "GGUF" : nil, h.downloads.map { t("{count} downloads", ["count": $0]) }, h.gated ? t("needs a token") : nil), icon: "model") {
                        open = Opened(id: h.id)
                    }
                    .padding(.horizontal, 16)
                }
            }
        }
    }
}

/// Something from the network that may take too long. The core doesn't stop when it is told to, so
/// after the time it is left behind; a group of tasks would wait for it anyway.
nonisolated enum Limit {
    static func seconds<T: Sendable>(_ seconds: Double, _ body: @escaping @Sendable () async throws -> T) async throws -> T {
        let wait = Locked<CheckedContinuation<T, any Error>?>(nil)
        @Sendable func answer(_ result: Result<T, any Error>) { wait.withLock { w in defer { w = nil }; return w }?.resume(with: result) }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { c in
                wait.withLock { $0 = c }
                // Cancelled before there was anybody to tell.
                if Task.isCancelled { return answer(.failure(CancellationError())) }
                let work = Task {
                    do { answer(.success(try await body())) } catch { answer(.failure(error)) }
                }
                Task {
                    try? await Task.sleep(for: .seconds(seconds))
                    answer(.failure(Problem(tk("This is taking too long. Try it again."), fix: .retry)))
                    work.cancel()
                }
            }
        } onCancel: {
            answer(.failure(CancellationError()))
        }
    }
}

/// What of a model to download: a version, and with "All files" also each file by itself.
struct ModelPanel: View {
    let source: String
    @State private var title = ""
    @Environment(PrismStore.self) private var store

    var body: some View {
        Loading(id: source) {
            guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
            let source = source.trimmingCharacters(in: .whitespacesAndNewlines)
            return try await Limit.seconds(45) { try await core.modelOpen(input: source) }
        } content: { model in
            ModelFiles(model: model)
        } skeleton: {
            Panel(source, height: .tall) { SkeletonRows() }
        }
        // While it is read, and with an error, the panel is still a panel that can be closed.
        .modifier(ModelFrame(title: source))
    }
}

private struct ModelFrame: ViewModifier {
    let title: String
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        content.frame(maxWidth: .infinity, maxHeight: .infinity).background(theme.overlay.ignoresSafeArea()).presentationBackground(theme.overlay)
    }
}

/// The choice itself, apart from the view so it can be tested.
nonisolated struct ModelPick: Equatable, Sendable {
    let model: Model
    var variant: String?
    var paths: Set<String>

    init(_ model: Model) {
        self.model = model
        variant = model.variant
        paths = []
        paths = Self.free(model, model.files.filter(\.suggested).map(\.path))
    }

    /// What isn't here nor in the list yet.
    private static func free(_ m: Model, _ all: [String]) -> Set<String> {
        let done = Set(m.files.filter { $0.onDisk || $0.listed }.map(\.path))
        return Set(all).subtracting(done)
    }

    mutating func pick(variant label: String) {
        guard let v = model.variants.first(where: { $0.label == label }) else { return }
        variant = label
        paths = Self.free(model, v.files + model.extras)
    }

    mutating func toggle(_ path: String) {
        if paths.remove(path) == nil { paths.insert(path) }
        variant = model.variants.first { Self.free(model, $0.files + model.extras) == paths && !paths.isEmpty }?.label
    }

    var size: UInt64 { model.files.reduce(0) { $0 + (paths.contains($1.path) ? $1.size : 0) } }
    var fits: Bool { model.freeSpace.map { $0 > size } ?? true }
}

private struct ModelFiles: View {
    let model: Model
    @State private var pick: ModelPick
    @State private var all: Bool
    @State private var problem: Problem?
    @Environment(PrismStore.self) private var store
    @Environment(Notices.self) private var notices
    @Environment(\.openURL) private var openURL
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    init(model: Model) {
        self.model = model
        _pick = State(initialValue: ModelPick(model))
        _all = State(initialValue: model.variants.isEmpty)
    }

    var body: some View {
        Panel(model.id, height: .tall) {
            Text(Format.line(model.dataset ? t("Dataset") : model.task, model.downloads.map { t("{count} downloads", ["count": $0]) }, model.likes.map { "\($0) ♥" })).type(.caption, digits: true)
                .foregroundStyle(theme.text2)
            if model.gated {
                note(t("This model is gated: accept its terms on its Hugging Face page, then add an access token so Prism can download it."), "lock", theme.warning)
            }
            ActionButton(t("Open the model’s page"), icon: "external", kind: .ghost, small: true) { if let url = URL(string: model.pageUrl) { openURL(url) } }
            if !model.variants.isEmpty {
                Text(t("Version")).type(.headline).accessibilityAddTraits(.isHeader)
                VStack(spacing: 0) {
                    ForEach(model.variants, id: \.label) { v in
                        choice(v.label, Format.line(Format.bytes(v.size), v.label == model.variant ? t("Recommended") : nil), on: pick.variant == v.label) { pick.pick(variant: v.label) }
                    }
                }
                ActionButton(all ? t("Fewer files") : t("All files ({count})", ["count": model.files.count]), kind: .ghost, small: true) { all.toggle() }
            }
            if all {
                LazyVStack(spacing: 0) {
                    ForEach(model.files, id: \.path) { f in
                        let here = f.onDisk || f.listed
                        Button { pick.toggle(f.path) } label: {
                            HStack(spacing: 12) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(f.path).type(.body).lineLimit(2).truncationMode(.middle).multilineTextAlignment(.leading)
                                    Text(Format.line(Format.bytes(f.size), f.onDisk ? t("Already on this device") : f.listed ? t("Already in the list") : nil)).type(.caption, digits: true).foregroundStyle(theme.text2)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                if !here { CheckMark(on: pick.paths.contains(f.path)) }
                            }
                            .frame(minHeight: 52)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(PressStyle(scale: 0.99))
                        .disabled(here)
                        .accessibilityAddTraits(pick.paths.contains(f.path) ? .isSelected : [])
                    }
                }
            }
            if let problem { note(t(problem.text), "warning", theme.danger) }
        } footer: {
            VStack(spacing: 8) {
                Text(Format.line(pick.fits ? nil : t("Not enough free space"), model.freeSpace.map { t("{size} free", ["size": Format.bytes($0)]) })).type(.caption, digits: true)
                    .foregroundStyle(pick.fits ? theme.text2 : theme.danger)
                MobileButtons(
                    title: pick.paths.isEmpty ? t("Nothing to download") : t("Download {size}", ["size": Format.bytes(pick.size)]), need: pick.paths.isEmpty ? .nothing : store.mobileNeed(pick.size), size: pick.size
                ) { await start($0) }
                    .disabled(pick.paths.isEmpty || !pick.fits)
            }
        }
    }

    private func note(_ text: String, _ icon: String, _ color: Color) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Icon(icon, size: 19).foregroundStyle(color)
            Text(text).type(.body)
        }
        .accessibilityElement(children: .combine)
    }

    private func choice(_ name: String, _ detail: String, on: Bool, pick: @escaping () -> Void) -> some View {
        Button(action: pick) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(name).type(.strong)
                    Text(detail).type(.caption, digits: true).foregroundStyle(theme.text2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if on { Icon("check", size: 20).foregroundStyle(theme.accent) }
            }
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }

    private func start(_ data: MobileAnswer) async {
        guard let core = store.core else { return }
        do {
            let count = try await core.modelDownload(model: model, paths: Array(pick.paths), overMobile: data == .over, wifiOnly: data == .wait ? true : nil)
            dismiss.forSure()
            notices.say(t("{count} files will wait for their turn", ["count": count]), icon: "download")
        } catch { problem = Problem(error) }
    }
}
