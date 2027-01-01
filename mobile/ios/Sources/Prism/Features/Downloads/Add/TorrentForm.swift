import PrismCore
import PrismShared
import SwiftUI

/// A magnet or a `.torrent`: which of its files, and where to.
@Observable
final class TorrentForm: Identifiable {
    let source: String
    private(set) var offer: TorrentOffer?
    private(set) var tree: FileTree?
    private(set) var problem: Problem?
    var picked: Set<UInt32> = []
    var folder: String?
    var wifiOnly = false
    var at = Start.now
    /// "More options" are open.
    var more = false
    /// What was tapped about mobile data.
    var data = MobileAnswer.unsaid
    @ObservationIgnored private var task: Task<TorrentOffer, any Error>?

    init(source: String) { self.source = source }

    /// Only a magnet or a link can be added before anybody says what is in it.
    var canGoBlind: Bool { !source.hasPrefix("/") && !source.hasPrefix("file:") }

    /// The name a magnet carries, or the file's.
    var name: String {
        if let offer { return offer.name.short }
        let named = URLComponents(string: source)?.queryItems?.first { $0.name == "dn" }?.value?.replacingOccurrences(of: "+", with: " ")
        return named?.short ?? (source.hasPrefix("magnet:") ? "Magnet" : ((source as NSString).lastPathComponent.removingPercentEncoding ?? source))
    }

    var size: UInt64 { tree?.size(of: picked) ?? 0 }

    func open(_ store: PrismStore) async {
        guard offer == nil, task == nil else { return }
        problem = nil
        let source = source
        let t = Task {
            await FileBin.shared.settle()
            return try await store.ready().torrentOpen(source: source)
        }
        task = t
        defer { task = nil }
        do {
            let o = try await t.value
            guard !Task.isCancelled else { return }
            tree = FileTree(o.files.map { .init(id: $0.index, path: $0.path, size: $0.size, icon: $0.icon, tint: $0.tint) })
            picked = Set(o.files.filter(\.picked).map(\.index))
            offer = o
        } catch {
            if !Task.isCancelled, !(error is CancellationError) { problem = Problem(error) }
        }
    }

    func close() { task?.cancel() }

    func add(_ start: Start, _ store: PrismStore) async throws -> Item {
        let core = try store.ready()
        if let o = offer {
            let item = try await core.torrentAdd(offerId: o.id, picked: picked.sorted(), saveDir: folder, start: start, wifiOnly: wifiOnly || data == .wait ? true : nil, overMobile: data == .over)
            Slip.shared.started([item])
            return item
        }
        guard canGoBlind else { throw problem ?? Problem(tk("The file can't be read.")) }
        close()
        let source = source, over = data == .over
        let item = try await store.run { try $0.torrentAddBlind(source: source, overMobile: over) }
        // It is added running; another answer stops it again. A queue takes it from there and starts
        // it by itself when it runs.
        if start != .now {
            try await store.run { core in
                core.pauseItems(ids: [item.id])
                if case .queue(let id) = start { core.moveToQueue(ids: [item.id], queueId: id) }
            }
        }
        return item
    }
}

struct TorrentFormView: View {
    @Bindable var form: TorrentForm
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    private var always: Bool { store.settings?.mobile.network.torrentsWifiOnly == true }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 14) {
                IconTile("torrent", tint: theme.type("type-archive"))
                VStack(alignment: .leading, spacing: 2) {
                    Text(form.name).type(.strong).lineLimit(3).truncationMode(.middle)
                    Text(form.offer.map { Format.line(Format.bytes($0.size), t("{count} files", ["count": $0.files.count])) } ?? "BitTorrent").type(.caption, digits: true)
                        .foregroundStyle(theme.text2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .accessibilityElement(children: .combine)
            if let o = form.offer, let tree = form.tree {
                if let id = o.already, let item = store.item(id) {
                    Note(text: t("This torrent is already in the list."))
                    ItemLine(item: item)
                } else {
                    Fold(title: t("More options"), need: form.size, open: $form.more) {
                        Card(padding: 0) {
                            VStack(spacing: 0) {
                                FolderRow(folder: $form.folder, usual: t("By category"))
                                RowLine()
                                WhenRow(at: $form.at)
                                RowLine()
                                // Settings can say it for all of them; then this one can't say no.
                                SwitchRow(
                                    title: t("Wi-Fi only"), detail: always ? t("On for all torrents in Settings › Mobile data & battery.") : nil, icon: "wifi",
                                    on: Binding { always || form.wifiOnly } set: { form.wifiOnly = $0 }
                                )
                                .disabled(always)
                            }
                            .padding(.horizontal, 16).padding(.vertical, 4)
                        }
                    }
                    PickedLine(picked: form.picked.count, of: o.files.count, size: form.size) {
                        form.picked = form.picked.count == o.files.count ? [] : Set(o.files.map(\.index))
                    }
                    FileTreeView(tree: tree, picked: $form.picked)
                }
            } else if let p = form.problem {
                Note(icon: "warning", tone: .warning, text: t(p.text))
                ActionButton(t("Try again"), icon: "retry", kind: .secondary, small: true) { await form.open(store) }
            } else {
                ProgressBeam(fraction: nil)
                Text(form.canGoBlind ? t("Asking others what is in it. You don't have to wait: all of it downloads then.") : t("Reading…")).type(.caption)
                    .foregroundStyle(theme.text2)
            }
        }
        .task { await form.open(store) }
        .onDisappear { form.close() }
    }
}

/// A download that is in the list already, with the way to it.
struct ItemLine: View {
    @Held var item: Item
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    var body: some View {
        ListRow(item.title, detail: item.line(store.live(item.id).progress), action: { nav.show(item: item.id) }) { Thumbnail(item) } trailing: { Chevron() }
    }
}
