import PrismCore
import PrismShared
import SwiftUI
import UniformTypeIdentifiers

/// "Add download". A pasted link turns the sheet into what it leads to; without one it offers the
/// other ways to add something.
struct AddPanel: View {
    private enum Way: Hashable { case link, list, pattern, site, model }

    @State private var way = Way.link
    /// The rarer ways are unfolded.
    @State private var others = false
    @State private var form: AddForm?
    /// The text the form was made of.
    @State private var made = ""
    @State private var wrong: Problem?
    @State private var pattern = ""
    @State private var choosing = false
    /// It was added and the sheet is on its way out: a tap meant for it must not open anything.
    @State private var over = false
    /// The text it was added from.
    @State private var done = ""
    @State private var grab = GrabForm()
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme

    private var text: String { nav.draft.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        @Bindable var nav = nav
        Panel(title, height: isLong ? .tall : .fit, keep: !nav.draft.isEmpty || form != nil || grab.running, back: way == .link ? nil : { withAnimation(Moves.change(calm)) { way = .link } }) {
            VStack(alignment: .leading, spacing: 16) {
                switch way {
                case .link:
                    HStack(spacing: 10) {
                        Field(
                            t("Link"), prompt: "https://", text: $nav.draft, icon: "link", problem: wrong.map { t($0.text) }, plain: true,
                            lines: form == nil ? 1...4 : 1...2, single: true, keyboard: .URL, submit: .go
                        ) { if form == nil { Task { await look(now: true) } } }
                            .accessibilityIdentifier("add.url")
                        // The field itself has a button that clears it.
                        if nav.draft.isEmpty { paste }
                    }
                    if let form { AddFormView(form: form) } else if nav.draft.isEmpty { ways }
                case .list: ListForm(text: $nav.draft, problem: wrong)
                case .pattern: PatternForm(text: $pattern, problem: wrong) { Task { await make() } }
                case .site: GrabFormView(form: grab)
                case .model: ModelSearch { id in take(.model(ModelForm(source: id)), nav.draft) }
                }
            }
            .overlay { TapSink().allowsHitTesting(over) }
        } footer: { footer.overlay { TapSink().allowsHitTesting(over) } }
        .onChange(of: nav.draft, initial: true) { old, new in
            // The end of the writing, not another link (`Field.single`).
            if way == .link, Field.ended(old, new) { return }
            wrong = nil
            // The next link came before this sheet was gone: it stays, for that one.
            if over, new != done, !new.isEmpty { (over, nav.used) = (false, nil) }
            if new.isEmpty { made = "" }
            guard way == .link, new != made else { return }
            if form != nil { form = nil }
            // Typing goes on; pasting or a link from elsewhere is complete at once.
            if old == new || new == nav.offered || Self.pasted(old, new) { Task { await look(now: false) } }
        }
        // Not before: the sheet would change once more while it goes away.
        // And only its own text: another link may already be waiting there for the next sheet.
        .onDisappear {
            if over, nav.draft == done { nav.draft = "" }
            nav.used = nil
        }
        .onChange(of: torrent) { _, url in if let url { Task { await open(torrentAt: url) } } }
        .onChange(of: pattern) { wrong = nil }
        .onChange(of: way) { wrong = nil }
        .fileImporter(isPresented: $choosing, allowedContentTypes: [UTType(filenameExtension: "torrent") ?? .data, .data]) { result in
            if case .success(let url) = result { Task { await open(torrent: url) } }
        }
    }

    /// The address of a file that turned out to be a torrent.
    private var torrent: String? { if case .file(let f) = form, f.isTorrent { f.url } else { nil } }

    private func open(torrentAt url: String) async {
        guard let core = store.core, case .asking(let ask)? = try? await core.openFromPage(url: url, title: nil, session: nil, torrentsAsk: true), torrent == url else { return }
        take(AddForm(ask), nav.draft)
    }

    /// More came at once than a key gives, also when it took the place of another link.
    nonisolated static func pasted(_ old: String, _ new: String) -> Bool {
        let same = zip(old, new).prefix { $0 == $1 }.count
        let end = zip(old.reversed(), new.reversed()).prefix { $0 == $1 }.count
        return new.count - same - min(end, min(old.count, new.count) - same) > 6
    }

    private var isLong: Bool {
        switch way {
        case .link: form?.isLong ?? false
        case .site: grab.project != nil
        case .model: true
        case .list, .pattern: false
        }
    }

    private var title: String {
        switch way {
        case .link: form?.title ?? t("New download")
        case .list: t("Several links at once")
        case .pattern: t("Numbered links")
        case .site: t("Site grabber")
        case .model: t("Download a model")
        }
    }

    private var paste: some View {
        PasteButton(payloadType: String.self) { texts in
            let text = texts.joined(separator: "\n")
            Task { @MainActor in nav.draft = text }
        }
        .buttonBorderShape(.capsule)
        .labelStyle(.titleAndIcon)
        .accessibilityIdentifier("add.paste")
    }

    /// The end of one of the other ways.
    private func on(_ title: String, _ icon: String, _ ready: Bool, _ action: @escaping () async -> Void) -> some View {
        ActionButton(title, icon: icon, wide: true, action: action).disabled(!ready).accessibilityIdentifier("add.next")
    }

    // ----- other ways than one link

    private var ways: some View {
        VStack(alignment: .leading, spacing: 0) {
            other("torrent", "type-archive", t("Torrent file"), t("A .torrent you have on the device")) { choosing = true }
            InsetLine()
            other("list", "type-document", t("Several links at once"), t("Any text with links in it"), to: .list)
            Fold(title: t("Other ways"), open: $others) {
                other("batch", "type-image", t("Numbered links"), "img[01-20].jpg", to: .pattern)
                InsetLine()
                other("grabber", "type-program", t("Site grabber"), t("Finds files on the pages of a site"), to: .site)
                InsetLine()
                other("model", "type-video", t("Hugging Face models"), t("Search and pick a version"), to: .model)
            }
        }
    }

    private func other(_ icon: String, _ tint: String, _ title: String, _ detail: String, to: Way) -> some View {
        other(icon, tint, title, detail) { withAnimation(Moves.change(calm)) { way = to } }
    }

    private func other(_ icon: String, _ tint: String, _ title: String, _ detail: String, _ action: @escaping () -> Void) -> some View {
        ListRow(title, detail: detail, icon: icon, tint: theme.type(tint), action: action)
    }

    // ----- the end of the sheet

    @ViewBuilder private var footer: some View {
        switch way {
        case .link:
            if let form {
                AddFormFooter(form: form) { added($0) }
            } else {
                StartButtons(enabled: !text.isEmpty) { _, _ in await go() }
            }
        case .site:
            if grab.running || grab.project != nil {
                StartButtons(title: t("Download {count} files", ["count": grab.picked.count]), enabled: !grab.picked.isEmpty, at: grab.at) { start, _ in
                    var n = 0
                    if await actions.attempt({ n = try await grab.add(start, store) }) { added(n) }
                }
            } else {
                on(t("Find files"), "search", !grab.url.trimmingCharacters(in: .whitespaces).isEmpty) { await grab.start(store) }
            }
        case .list: on(t("Show the links"), "list", !text.isEmpty) { await look(now: true) }
        case .pattern: on(t("Show the links"), "list", !pattern.isEmpty) { await make() }
        case .model: EmptyView()
        }
    }

    private func make() async {
        let pattern = pattern.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            let batch = try await store.run { try $0.batchFromPattern(pattern: pattern) }
            take(.links(LinksForm(batch)), nav.draft)
        } catch { wrong = Problem(error) }
    }

    /// Finds out what the text is and shows it.
    private func look(now: Bool) async {
        let text = text
        guard !text.isEmpty, let kind = try? await store.ready().looked(text), text == self.text else { return }
        // "img[01-20].jpg" pasted as a link is meant as twenty of them.
        if case .file = kind, !PatternForm.examples(text).isEmpty, let batch = try? await store.run({ try $0.batchFromPattern(pattern: text) }) {
            return take(.links(LinksForm(batch)), nav.draft)
        }
        guard let new = AddForm(kind) else {
            if now { wrong = Problem(tk("There is no link in this text.")) }
            return
        }
        take(new, nav.draft)
    }

    private func take(_ new: AddForm?, _ text: String) {
        guard let new else { return }
        withAnimation(Moves.change(calm)) {
            made = text
            form = new
            way = .link
        }
    }

    /// Without looking first: as if it was shared to Prism, with what the settings say.
    private func go() async {
        // Said at the field, once: a message would stand over the buttons.
        if let kind = try? await store.ready().looked(text), case .nothing = kind { return wrong = Problem(tk("There is no link in this text.")) }
        guard let state = await actions.add(text) else { return }
        if case .failed = state { return }
        nav.draft = ""
        // A question has already taken the place of this sheet.
        if case .add = nav.sheet { nav.closed() }
    }

    private func added(_ count: Int) {
        done = nav.draft
        over = true
        nav.used = done
        actions.added(count)
        nav.closed()
        // Now, not in a moment: the panel closed and the link gone.
        nav.saveNow()
    }

    /// The file is read right away: the right to it ends with the picker.
    private func open(torrent url: URL) async {
        await actions.attempt {
            let copy = try await Task.detached {
                let mine = url.startAccessingSecurityScopedResource()
                defer { if mine { url.stopAccessingSecurityScopedResource() } }
                let dir = FileManager.default.temporaryDirectory.appending(path: "torrents", directoryHint: .isDirectory)
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                let to = dir.appending(path: UUID().uuidString + ".torrent")
                try FileManager.default.copyItem(at: url, to: to)
                return to
            }.value
            take(.torrent(TorrentForm(source: copy.path)), nav.draft)
        }
    }
}

private extension Core {
    /// `linkKind` off the main thread: a pasted text can be long.
    nonisolated func looked(_ text: String) async -> LinkKind { await Task.detached { self.linkKind(input: text) }.value }
}
