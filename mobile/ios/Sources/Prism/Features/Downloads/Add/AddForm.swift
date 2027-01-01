import PrismCore
import PrismShared
import SwiftUI

/// What a link turned out to be, with everything that can be picked about it. The sheet that opens
/// after pasting and the one that asks about something shared show the same.
enum AddForm: Identifiable {
    case file(FileForm)
    case video(VideoForm)
    case torrent(TorrentForm)
    case links(LinksForm)
    case model(ModelForm)

    /// nil: there is no link in it.
    init?(_ kind: LinkKind) {
        switch kind {
        case .nothing: return nil
        case .file(let url): self = .file(FileForm(url: url))
        case .video(let url), .playlist(let url): self = .video(VideoForm(url: url))
        case .torrent(let source): self = .torrent(TorrentForm(source: source))
        case .model(let source): self = .model(ModelForm(source: source))
        case .several(let urls): self = .links(LinksForm(urls: urls))
        }
    }

    init(_ ask: Ask) {
        switch ask {
        case .file(let capture): self = .file(FileForm(capture))
        case .video(let url): self = .video(VideoForm(url: url))
        case .torrent(let source): self = .torrent(TorrentForm(source: source))
        case .links(let batch): self = .links(LinksForm(batch))
        case .model(let source): self = .model(ModelForm(source: source))
        }
    }

    var id: ObjectIdentifier {
        switch self {
        case .file(let f): ObjectIdentifier(f)
        case .video(let f): ObjectIdentifier(f)
        case .torrent(let f): ObjectIdentifier(f)
        case .links(let f): ObjectIdentifier(f)
        case .model(let f): ObjectIdentifier(f)
        }
    }

    var title: String {
        switch self {
        case .file: t("Download file")
        case .video(let f): f.isPlaylist ? t("Download playlist") : t("Download video")
        case .torrent: t("Add torrent")
        case .links: t("Download links")
        case .model: t("Download a model")
        }
    }

    /// A list of any length comes in it: the sheet takes the whole screen instead of growing with
    /// rows that aren't measured until they are seen.
    var isLong: Bool {
        switch self {
        case .file: false
        case .video(let f): f.isPlaylist
        case .torrent(let f): f.offer?.already == nil && (f.tree?.nodes.count ?? 0) > 0
        case .links, .model: true
        }
    }

    /// How much would come; nil when nobody knows.
    var size: UInt64? {
        switch self {
        case .file(let f): f.capture?.size
        case .video(let f): f.chosen.flatMap { f.size($0) }
        case .torrent(let f): f.offer == nil ? nil : f.size
        case .links(let f): f.size
        case .model(let f): f.size
        }
    }

    /// What is said about mobile data.
    func need(_ store: PrismStore) -> MobileNeed {
        switch self {
        case .file(let f): f.wifiOnly || f.capture?.probing == true ? .nothing : store.mobileNeed(size)
        case .video(let f): f.wifiOnly || f.offer == nil && !f.isPlaylist ? .nothing : store.mobileNeed(size)
        case .torrent(let f): f.wifiOnly ? .nothing : store.mobileNeed(size, torrent: true)
        case .links(let f): f.wifiOnly ? .nothing : store.mobileNeed(size)
        case .model: store.mobileNeed(size)
        }
    }

    /// When it starts; models only now.
    var at: Start {
        switch self {
        case .file(let f): f.at
        case .video(let f): f.at
        case .torrent(let f): f.at
        case .links(let f): f.at
        case .model: .now
        }
    }

    /// Adds it. How many downloads came of it.
    func add(_ start: Start, _ data: MobileAnswer, _ store: PrismStore) async throws -> Int {
        switch self {
        case .file(let f): f.data = data
        case .video(let f): f.data = data
        case .torrent(let f): f.data = data
        case .links(let f): f.data = data
        case .model: break
        }
        switch self {
        case .file(let f):
            _ = try await f.add(start, store)
            return 1
        case .video(let f): return try await f.add(start, store)
        case .torrent(let f):
            _ = try await f.add(start, store)
            return 1
        case .links(let f): return try await f.add(start, store)
        case .model(let f): return try await f.add(data, store)
        }
    }
}

struct AddFormView: View {
    let form: AddForm

    var body: some View {
        SwiftUI.Group {
            switch form {
            case .file(let f): FileFormView(form: f)
            case .video(let f): VideoFormView(form: f)
            case .torrent(let f): TorrentFormView(form: f)
            case .links(let f): LinksFormView(form: f)
            case .model(let f): ModelFormView(form: f)
            }
        }
        .id(form.id)
    }
}

/// The button of a form: what it does can be read on it, and it is off while there is nothing to do.
struct AddFormFooter: View {
    let form: AddForm
    /// It was added.
    let done: (Int) -> Void
    /// It is in the list, and still wanted once more.
    @State private var again = false
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions

    var body: some View {
        switch form {
        case .file(let f): file(f)
        case .video(let f):
            if f.stopped == nil {
                if f.isPlaylist { buttons(t("Download {count} videos", ["count": f.picked.count]), !f.picked.isEmpty) } else { buttons() }
            }
        case .torrent(let f):
            if f.offer?.already == nil { buttons(enabled(f)) }
        case .links(let f): buttons(t("Download {count} files", ["count": f.picked.count]), !f.picked.isEmpty)
        case .model(let f): buttons(f.model != nil && !f.picked.isEmpty)
        }
    }

    /// The main button is what helps: downloading an error or a web page is only the other choice.
    @ViewBuilder private func file(_ f: FileForm) -> some View {
        if again {
            buttons()
        } else if let item = f.capture?.already.flatMap({ store.item($0) }), !f.isPage {
            twice(item)
        } else if f.capture?.needsAuth == true {
            buttons(t("Sign in and download"), !f.user.isEmpty)
        } else if f.isPage, let page = f.capture?.url {
            VStack(spacing: 10) {
                ActionButton(t("Open the page"), icon: "globe", wide: true) {
                    nav.closed()
                    nav.openPage(page)
                }
                anyway(t("Download"))
            }
        } else if f.capture?.problem != nil {
            VStack(spacing: 10) {
                ActionButton(t("Try again"), icon: "retry", wide: true) { f.retry(store) }
                anyway(t("Download"))
            }
        } else {
            buttons()
        }
    }

    private func anyway(_ title: String) -> some View {
        ActionButton(form.at == .now ? title : WhenRow.words(form.at, store), kind: .secondary, wide: true) {
            // On mobile data there is one more thing to say.
            if form.need(store) == .nothing { await add(form.at, .unsaid) } else { again = true }
        }
        .accessibilityIdentifier("add.again")
    }

    /// The one that is here goes on; a second copy is only the other choice.
    private func twice(_ item: Item) -> some View {
        VStack(spacing: 10) {
            if [.start, .retry].contains(item.mainAction) {
                ActionButton(t("Resume"), icon: "resume", wide: true) {
                    await actions.start([item.id])
                    done(1)
                }
                .accessibilityIdentifier("add.resume")
            } else {
                ActionButton(t("Show it"), icon: "eye", wide: true) { nav.show(item: item.id) }.accessibilityIdentifier("add.show")
            }
            anyway(t("Download again"))
        }
    }

    /// What couldn't be read is no torrent to add; a magnet may still find somebody later.
    private func enabled(_ f: TorrentForm) -> Bool {
        f.offer == nil ? f.canGoBlind && (f.problem == nil || f.source.hasPrefix("magnet:")) : !f.picked.isEmpty
    }

    private func buttons(_ title: String = t("Download"), _ enabled: Bool = true) -> some View {
        StartButtons(title: title, enabled: enabled, at: form.at, need: enabled ? form.need(store) : .nothing, size: form.size) { await add($0, $1) }
    }

    private func buttons(_ enabled: Bool) -> some View { buttons(t("Download"), enabled) }

    private func add(_ start: Start, _ data: MobileAnswer) async {
        var n = 0
        if await actions.attempt({ n = try await form.add(start, data, store) }) { done(n) }
    }
}
