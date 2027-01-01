import PrismCore
import PrismShared
import SwiftUI

/// The detail of a download, one page: what it is, the one thing the user wants now, a few more by their
/// names, and three or four facts. Everything else is under "More details". A sheet on a phone, the
/// second column of a wide window.
struct ItemPanel: View {
    let id: String

    /// Inside of the panel, with a way back.
    enum Part: Hashable { case files, peers, connections }

    @State private var part: Part?
    /// It stays open as long as the panel does.
    @State private var more = false
    @State private var details: Details?
    @State private var job: ItemJob?
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.column) private var column
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @Environment(\.isShown) private var shown

    var body: some View {
        if let item = store.item(id) {
            let missing = Home.shared.missing.contains(id)
            Panel(
                part.map(title) ?? "", height: .half, column: column, head: part == nil ? AnyView(head(item, missing)) : nil,
                back: part == nil ? nil : { withAnimation(Moves.change(calm)) { part = nil } }
            ) {
                switch part {
                case .files: ItemFiles(item: item)
                case .peers: ItemPeers(item: item, details: details)
                case .connections: ItemConnections(item: item, details: details)
                case nil: page(item, missing)
                }
            }
            .itemJobs($job) { if $0 == .delete { close() } }
            // The detail knows more than the list: connections, the graph, the pieces.
            .task(id: Watch(item: item, on: phase == .active && shown)) { await watch(item) }
        } else {
            Panel(t("Details"), column: column) { EmptyState(t("This download is no longer in the list.")) }
        }
    }

    private struct Watch: Hashable {
        var status: Status
        var hold: Hold?
        var on: Bool
        init(item: Item, on: Bool) {
            status = item.status
            hold = item.hold
            self.on = on
        }
    }

    private func watch(_ item: Item) async {
        guard phase == .active, shown else { return }
        let id = id
        repeat {
            if let new = try? await store.run({ $0.details(id: id) }), !Task.isCancelled { details = new }
            try? await Task.sleep(for: .seconds(1))
        } while !Task.isCancelled && (item.status.isActive || store.seeding.contains { $0.id == id })
    }

    // ----- parts

    private func head(_ item: Item, _ missing: Bool) -> some View {
        let p = store.live(id).progress
        return HStack(spacing: 14) {
            Thumbnail(item, width: item.media?.thumbnail == nil ? 48 : 72, height: 48)
            VStack(alignment: .leading, spacing: 4) {
                Text(item.title).type(.strong).lineLimit(3).truncationMode(.middle).selectable()
                if let p, p.counts {
                    Counting(progress: p) { StatusLabel(look: state(item, missing, p, $0), digits: true) }.accessibilityElement().accessibilityLabel(state(item, missing, p).title)
                } else {
                    StatusLabel(look: state(item, missing, p))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(minHeight: 48)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }

    /// The state in a word, with the size when it is done.
    private func state(_ item: Item, _ missing: Bool, _ p: Progress?, _ now: Date? = nil) -> StatusLook {
        if item.trashed { return StatusLook(title: t("In the trash"), icon: "trash", tone: .neutral) }
        if missing { return StatusLook(title: t("File missing"), icon: "status-error", tone: .warning) }
        var look = item.state(p)
        if let p, p.counts, let said = p.said(now) { look.title = said }
        if item.status == .completed { look.title = Format.line(t("Downloaded"), item.size.map { Format.bytes($0) }) }
        return look
    }

    @ViewBuilder private func page(_ item: Item, _ missing: Bool) -> some View {
        if !item.trashed {
            // Nothing came and nothing will: then there is nothing to draw.
            if item.status != .completed, item.status != .failed || item.downloaded > 0, !item.isLink { ItemProgress(item: item, details: details) }
            trouble(item, missing)
        }
        if !item.isLink || item.mainAction == .start { main(item, missing) }
        tiles(item, missing)
        ForEach(jobs(item), id: \.id) { MediaJobRow(job: $0) }
        ItemFacts(item: item, parts: item.trashed || item.kind != .torrent ? [] : [.files, .peers]) { p in withAnimation(Moves.change(calm)) { part = p } }
        // Nothing more is known about a link that wasn't read yet, and nothing can be changed.
        if !item.isLink { fold(item, missing) }
    }

    @ViewBuilder private func fold(_ item: Item, _ missing: Bool) -> some View {
        Button { withAnimation(Moves.change(calm)) { more.toggle() } } label: {
            HStack(spacing: 7) {
                Text(more ? t("Fewer details") : t("More details (fold)")).type(.label).fontWeight(.semibold)
                Icon("chevron-down", size: 17).rotationEffect(.degrees(more ? 180 : 0))
            }
            .foregroundStyle(theme.accent)
            .frame(maxWidth: .infinity, minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle())
        .accessibilityIdentifier("detail.more")
        if more { rest(item, missing) }
    }

    /// What is wrong, in a sentence. What helps is the button under it.
    @ViewBuilder private func trouble(_ item: Item, _ missing: Bool) -> some View {
        if item.status == .failed {
            VStack(alignment: .leading, spacing: 10) {
                Text(item.error.map { t($0) } ?? t("Something went wrong")).type(.body).foregroundStyle(theme.danger).selectable()
            }
        } else if missing {
            Text(t("The file isn't in its folder any more. It was moved, renamed or deleted outside Prism.")).type(.body).foregroundStyle(theme.text2)
        } else if let note = item.archiveNote {
            Note(icon: "file-archive", tone: note.tone, text: note.text)
        }
    }

    /// The one thing the user most likely wants now.
    @ViewBuilder private func main(_ item: Item, _ missing: Bool) -> some View {
        if missing {
            ActionButton(t("Download again"), icon: "download-again", wide: true) { await actions.again([id]) }.disabled(!item.hasAddress)
        } else if item.needsUser {
            let way = item.wants(store)
            ActionButton(way.title, icon: way.icon, wide: true) { await actions.solve(item, nav: nav) { job = ItemJob($0, $1) } }.accessibilityIdentifier("detail.main")
        } else {
            let action = item.mainAction
            ActionButton(action == .open && item.openIcon == "play" ? t("Play") : action.title, icon: action == .open ? item.openIcon : action.icon, wide: true) {
                if action == .open { close() }
                await actions.main(item)
            }
            .accessibilityIdentifier("detail.main")
        }
    }

    /// At most four more, each with its word.
    private func tiles(_ item: Item, _ missing: Bool) -> some View {
        let done = item.status == .completed
        return DeedTiles {
            if item.trashed {
                DeedTile(t("Delete permanently"), icon: "delete", danger: true) { job = ItemJob(.delete, [item]) }
            } else {
                if done, !missing {
                    ShareLink(item: item.file) { DeedFace(title: t("Share"), icon: "share-up") }.buttonStyle(PressStyle())
                    DeedTile("Prism Send", icon: "send") {
                        close()
                        actions.send(item, nav: nav)
                    }
                    if item.kind != .torrent { DeedTile(t("Move"), icon: "folder") { job = ItemJob(.move, [item]) } }
                } else if !done {
                    // Its main button solves something, so pausing stands here.
                    if item.hold == .wifi { DeedTile(t("Pause"), icon: "pause") { await actions.pause([id]) } }
                    if item.kind != .received, item.status != .failed, !item.isLink { DeedTile(t("Speed limit"), icon: "speed-limiter") { job = ItemJob(.limit, [item]) } }
                    if item.hasAddress, let url = URL(string: item.pageURL) {
                        ShareLink(item: url) { DeedFace(title: t("Share link"), icon: "share-up") }.buttonStyle(PressStyle())
                    }
                }
                if done, !missing {
                    Menu { RemoveItems(items: [item], files: true, gone: { if job == nil { close() } }) { job = ItemJob($0, $1) } } label: { DeedFace(title: t("Delete"), icon: "delete") }
                        .accessibilityIdentifier("detail.delete")
                } else {
                    DeedTile(t("Delete"), icon: "delete") {
                        await actions.remove([item]) { job = ItemJob($0, $1) }
                        if job == nil { close() }
                    }
                    .accessibilityIdentifier("detail.delete")
                }
            }
        }
    }

    /// Converting and making smaller of this file, as long as Prism runs.
    private func jobs(_ item: Item) -> [MediaJob] {
        item.status == .completed ? store.mediaJobs.filter { $0.inputs.contains(item.path) && $0.state != .cancelled }.suffix(3) : []
    }

    private func title(_ part: Part) -> String {
        switch part {
        case .files: t("Files")
        case .peers: t("Peers")
        case .connections: t("Connections")
        }
    }

    // ----- more details

    @ViewBuilder private func rest(_ item: Item, _ missing: Bool) -> some View {
        let done = item.status == .completed
        // The words of the server or the system, as they came.
        if item.status == .failed, let more = item.errorDetail, !more.isEmpty { Text(more).type(.mono).foregroundStyle(theme.text2).selectable() }
        if !done, item.kind != .received, !item.trashed {
            Card(padding: 0) {
                // Where Settings say it for everything, this one can't say no.
                SwitchRow(
                    title: t("Wi-Fi only"), detail: item.wifiNote(all: store.onlyWifi), icon: "wifi",
                    on: Binding { item.keptToWifi } set: { on in Task { await actions.keep(item, toWifi: on, nav: nav) } }
                )
                .disabled(store.onlyWifi)
                .accessibilityIdentifier("detail.wifi")
                .padding(.horizontal, 16).padding(.vertical, 6)
            }
            if let h = details?.speedHistory, h.count > 3 { Card { SpeedGraph(samples: h) } }
        }
        ItemFacts(item: item, all: true, parts: done || item.trashed || item.kind == .received ? [] : [.connections]) { p in withAnimation(Moves.change(calm)) { part = p } }
        if !item.trashed {
            Card(padding: 0) {
                VStack(spacing: 0) {
                    let deeds = deeds(item, missing)
                    ForEach(Array(deeds.enumerated()), id: \.offset) { n, d in
                        if n > 0 { InsetLine(from: 32) }
                        OnceButton(action: d.action) { _ in
                            HStack(spacing: 12) {
                                Icon(d.icon, size: 20).foregroundStyle(theme.text2)
                                Text(d.title).type(.body).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .frame(minHeight: 48)
                            .contentShape(Rectangle())
                        }
                    }
                }
                .padding(.horizontal, 16).padding(.vertical, 4)
            }
        }
    }

    private struct Deed {
        var title, icon: String
        var action: () async -> Void
    }

    /// What is needed now and then.
    private func deeds(_ item: Item, _ missing: Bool) -> [Deed] {
        var all: [Deed] = []
        func add(_ title: String, _ icon: String, _ action: @escaping () async -> Void) { all.append(Deed(title: title, icon: icon, action: action)) }
        func ask(_ title: String, _ icon: String, _ kind: ItemJob.Kind) { add(title, icon) { job = ItemJob(kind, [item]) } }
        let done = item.status == .completed
        if done, !missing {
            if PhotoSaver.takes(item) { add(t("Save in Photos"), "file-image") { await actions.photos(item) } }
            if item.extractable, item.archive?.state != .extracting { add(t("Extract here"), "file-archive") { await actions.extract(item) { job = ItemJob($0, $1) } } }
            if ["type-video", "type-audio", "type-image"].contains(item.tint) {
                ask(t("Convert to…"), "convert", .convert)
                ask(t("Make smaller"), "shrink", .shrink)
            }
        }
        // The data of a torrent is bound to its folder and its names.
        if item.kind != .torrent, !missing {
            ask(t("Rename"), "rename", .rename)
            if !done { ask(t("Move to folder"), "folder", .move) }
        }
        ask(t("Move to category"), "tag", .category)
        if !done { ask(t("Move to queue"), "queue", .queue) }
        ask(t("Description"), "message", .note)
        add(item.pinned ? t("Don't keep in list") : t("Keep in list"), "lock") { await actions.keep([id], !item.pinned) }
        guard item.hasAddress else { return all }
        if let page = item.page {
            add(t("Open the page"), "globe") {
                close()
                nav.openPage(page)
            }
        }
        if !done, item.kind == .http || item.kind == .ftp { ask(t("Change address"), "link", .address) }
        if !missing {
            add(t("Download again"), "download-again") { if done || item.downloaded > 0 { job = ItemJob(.again, [item]) } else { await actions.again([id]) } }
        }
        return all
    }

    private func close() { if let column { column.close() } else { dismiss.forSure() } }
}

extension Item {
    /// The web page it came from.
    nonisolated var page: String? {
        guard kind != .received, kind != .torrent, let page = media?.pageUrl ?? referer, page.hasPrefix("http") else { return nil }
        return page
    }
}

/// How far it is: big numbers, the file with its parts, the speed of the last minute.
private struct ItemProgress: View {
    @Held var item: Item
    @Held var details: Details?
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        let p = store.live(item.id).progress
        VStack(alignment: .leading, spacing: 14) {
            // One text, so both stand on the same line at every size.
            (Text(item.fraction(p).map(Format.percent) ?? "").font(TextStyle.hero.font(scale: theme.scale, letters: letters).monospacedDigit())
                + Text("  ").font(TextStyle.body.font(scale: theme.scale))
                + Text(item.amount(p) ?? "").font(TextStyle.body.font(scale: theme.scale).monospacedDigit()).foregroundStyle(theme.text2))
            .contentTransition(.identity)
            let runs = details.map(FileMap.of) ?? []
            if runs.isEmpty { ProgressBeam(fraction: item.fraction(p), color: theme.tone(item.look(p).tone), active: item.isRunning) } else { FileMap(runs: runs) }
            if item.isRunning {
                HStack(spacing: 8) {
                    tile(t("Speed"), Format.speed(p?.speed ?? 0))
                    tile(t("Time left"), p?.etaSecs.map { Format.eta($0) } ?? "—")
                    tile(item.kind == .torrent ? t("Peers") : t("Connections"), "\(p?.connections ?? 0)")
                }
            }
        }
    }

    private func tile(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).type(.tiny).foregroundStyle(theme.text2).lineLimit(1).minimumScaleFactor(0.7)
            Text(value).type(.strong, digits: true).lineLimit(1).minimumScaleFactor(0.6)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(theme.well, in: RoundedRectangle(cornerRadius: Look.inner, style: .continuous))
        .accessibilityElement(children: .combine)
    }
}

/// The plain facts: the few that matter, or the others under "More details".
private struct ItemFacts: View {
    @Held var item: Item
    var all = false
    let parts: [ItemPanel.Part]
    let open: (ItemPanel.Part) -> Void
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        let facts = all ? others : first
        if !facts.isEmpty || !parts.isEmpty {
            Card(padding: 0) {
                VStack(spacing: 0) {
                    ForEach(Array(facts.enumerated()), id: \.offset) { i, f in
                        if i > 0 { InsetLine(from: 0) }
                        FactRow(name: f.0, value: f.1, long: f.2)
                    }
                    ForEach(parts, id: \.self) { p in
                        InsetLine(from: 0)
                        Button { open(p) } label: {
                            HStack(spacing: 8) {
                                Text(p == .files ? t("Files") : p == .peers ? t("Peers") : t("Connections")).type(.body).foregroundStyle(theme.text2)
                                Spacer(minLength: 0)
                                if p != .files, let n = store.live(item.id).progress?.connections, n > 0 { Text("\(n)").type(.body, digits: true) }
                                Chevron()
                            }
                            .frame(minHeight: 48)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(PressStyle(scale: 0.99))
                        .accessibilityIdentifier("detail.\(p)")
                    }
                }
                .padding(.horizontal, 16).padding(.vertical, 4)
            }
        }
    }

    private var first: [(String, String, Bool)] {
        var f: [(String, String, Bool)] = []
        if !item.host.isEmpty { f.append((item.kind == .received ? t("From (sender)") : t("Web"), item.host, false)) }
        f.append((item.status == .completed ? t("Saved in") : t("Save to"), FolderTree.downloads.title(item.saveDir), false))
        if let d = item.finishedAt, item.status == .completed { f.append((t("Downloaded"), Format.date(d), false)) } else { f.append((t("Added"), Format.date(item.addedAt), false)) }
        return f
    }

    private var others: [(String, String, Bool)] {
        var f: [(String, String, Bool)] = []
        if item.title != item.fileName { f.append((t("File name"), item.fileName, false)) }
        if let s = item.size { f.append((t("Size"), Format.bytes(s), false)) }
        if let q = item.media?.quality { f.append((t("Quality"), q, false)) }
        if let a = item.media?.partStart ?? item.media?.partEnd.map({ _ in 0 }) {
            f.append((t("Part"), "\(Format.clock(a)) – \(item.media?.partEnd.map { Format.clock($0) } ?? t("the end"))", false))
        }
        if let c = store.category(item.category) { f.append((t("Category"), displayName(c.name), false)) }
        if let q = store.queues.first(where: { $0.id == item.queueId }), item.status != .completed { f.append((t("Queue"), displayName(q.name), false)) }
        if item.speedLimit > 0, item.status != .completed { f.append((t("Speed limit"), Format.speed(item.speedLimit), false)) }
        if !item.description.isEmpty { f.append((t("Description"), item.description, false)) }
        if item.finishedAt != nil, item.status == .completed { f.append((t("Added"), Format.date(item.addedAt), false)) }
        if item.resumable == false, item.status != .completed { f.append((t("Resuming"), t("The server can't continue it; after a pause it starts again."), false)) }
        if item.hasAddress, !item.url.hasPrefix("torrent:") { f.append((t("Address"), item.url, true)) }
        if let c = item.checksum { f.append((t("Checksum"), c, true)) }
        return f
    }
}

/// "Size    50 MB". What wouldn't fit beside its name (an address, a description, anything with the
/// largest letters) goes under it.
private struct FactRow: View {
    let name: String
    let value: String
    /// An address or a checksum: letters of one width, and it can be copied.
    let long: Bool
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        SwiftUI.Group {
            if long {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(name).type(.body).foregroundStyle(theme.text2)
                        Text(value).type(.mono).lineLimit(3).truncationMode(.middle).selectable()
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    IconButton("copy", "\(t("Copy")): \(name)", kind: .bare) { actions.copy(value, saying: t("Copied")) }.padding(.trailing, -10)
                }
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: 16) {
                        Text(name).type(.body).foregroundStyle(theme.text2).fixedSize()
                        Spacer(minLength: 0)
                        Text(value).type(.body, digits: true).fixedSize()
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(name).type(.body).foregroundStyle(theme.text2)
                        Text(value).type(.body, digits: true).lineLimit(8).truncationMode(.middle).selectable()
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .padding(.vertical, 10)
        .frame(minHeight: 48)
        .accessibilityElement(children: long ? .contain : .combine)
    }
}

/// The parts of the file and who downloads them.
private struct ItemConnections: View {
    @Held var item: Item
    @Held var details: Details?
    @Environment(\.theme) private var theme

    var body: some View {
        let d = details
        let runs = d.map(FileMap.of) ?? []
        // Straight in the stack of the panel: many stacks in each other are measured over and over.
        SwiftUI.Group {
            if !runs.isEmpty {
                Text(t("File map")).type(.strong).accessibilityAddTraits(.isHeader)
                FileMap(runs: runs, height: 28)
                if let d, d.piecesTotal > 0 {
                    Text(t("Pieces {done} / {total}", ["done": Int(d.piecesDone), "total": Int(d.piecesTotal)])).type(.caption, digits: true)
                        .foregroundStyle(theme.text2)
                }
            }
            let parts = (d?.segments ?? []).sorted { $0.start < $1.start }.enumerated().filter { $0.element.state != "done" }
            if parts.isEmpty {
                if item.kind != .torrent || runs.isEmpty { Text(t("No active connections.")).type(.body).foregroundStyle(theme.text2) }
            } else {
                VStack(spacing: 0) {
                    ForEach(parts.prefix(32), id: \.offset) { i, s in
                        HStack(spacing: 12) {
                            Circle().fill(theme.spectrum(i)).frame(width: 10, height: 10)
                            VStack(alignment: .leading, spacing: 5) {
                                Text(Format.line(t("{done} of {total}", ["done": Format.bytes(s.pos - min(s.start, s.pos)), "total": Format.bytes(s.end - min(s.start, s.end))]), s.speed > 0 ? Format.speed(s.speed) : s.state == "active" ? t("Connecting") : t("Waiting")))
                                    .type(.caption, digits: true).lineLimit(1).minimumScaleFactor(0.8)
                                ProgressBeam(fraction: s.end > s.start ? Double(s.pos - min(s.start, s.pos)) / Double(s.end - s.start) : nil, color: theme.spectrum(i), height: 4)
                            }
                        }
                        .frame(minHeight: 46)
                        .accessibilityElement(children: .combine)
                    }
                }
            }
        }
    }
}

/// The files of a torrent; those without a mark aren't downloaded.
private struct ItemFiles: View {
    @Held var item: Item
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @State private var picked: Set<UInt32> = []
    @State private var saved: Set<UInt32> = []
    @State private var saving: Task<Void, Never>?

    var body: some View {
        Loading(id: "\(item.id) \(item.status == .completed)") {
            guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
            let files = try await core.torrentFiles(id: item.id)
            saved = Set(files.filter(\.picked).map(\.index))
            picked = saved
            // A finished one only shows what came: nothing can be added to it here any more.
            return FileTree(files.filter { $0.picked || item.status != .completed }.map { .init(id: $0.index, path: $0.path, size: $0.size, icon: $0.icon, tint: $0.tint) })
        } content: { tree in
            if item.status == .completed {
                FileTreeView(tree: tree, picked: .constant(saved), fixed: true)
            } else {
                FileTreeView(tree: tree, picked: $picked)
            }
        } skeleton: { SkeletonRows(count: 4) }
        .onChange(of: picked) { _, new in
            saving?.cancel()
            guard new != saved else { return }
            guard !new.isEmpty else {
                actions.notices.say(t("At least one file has to stay."), icon: "info", tone: .info)
                picked = saved
                return
            }
            // A few taps after each other are one change.
            saving = Task {
                try? await Task.sleep(for: .milliseconds(500))
                guard !Task.isCancelled else { return }
                var ok = false
                await actions.ours([item.id]) { ok = await actions.attempt { try await actions.core().setTorrentFiles(id: item.id, picked: new.sorted()) } }
                if ok { saved = new } else { picked = saved }
            }
        }
    }
}

/// Who a torrent comes from and who it goes to.
private struct ItemPeers: View {
    @Held var item: Item
    @Held var details: Details?
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        let seed = store.seeding.first { $0.id == item.id } ?? details?.seed
        VStack(alignment: .leading, spacing: 16) {
            if item.status == .completed {
                Card {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 12) {
                            IconTile("upload", tint: seed == nil ? theme.text2 : theme.success)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(seed == nil ? t("Not seeding") : seed?.held == nil ? t("Seeding") : t("Seeding is waiting")).type(.strong)
                                Text(about(seed)).type(.caption, digits: true).foregroundStyle(theme.text2)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        ActionButton(seed == nil ? t("Start seeding") : t("Stop seeding"), icon: seed == nil ? "play" : "pause", kind: .secondary, wide: true) {
                            await actions.attempt {
                                if seed == nil { try await actions.core().startSeeding(id: item.id) } else { try await actions.core().stopSeeding(id: item.id) }
                            }
                        }
                    }
                }
            }
            let peers = details?.peers ?? []
            if peers.isEmpty {
                Text(t("No peers connected yet.")).type(.body).foregroundStyle(theme.text2)
            } else {
                VStack(alignment: .leading, spacing: 0) {
                    Text(t("Connected: {count}", ["count": peers.count])).type(.caption, digits: true).foregroundStyle(theme.text2)
                    ForEach(Array(peers.prefix(60).enumerated()), id: \.offset) { _, p in
                        HStack(spacing: 10) {
                            VStack(alignment: .leading, spacing: 1) {
                                Text(p.address).type(.mono).lineLimit(1).truncationMode(.middle)
                                Text(p.client ?? t("Unknown program")).type(.caption).foregroundStyle(theme.text2).lineLimit(1)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            VStack(alignment: .trailing, spacing: 1) {
                                Text(Format.speed(p.speed)).type(.caption, digits: true)
                                Text(Format.bytes(p.downloaded)).type(.caption, digits: true).foregroundStyle(theme.text2)
                            }
                        }
                        .frame(minHeight: 48)
                        .accessibilityElement(children: .combine)
                    }
                }
            }
        }
    }

    private func about(_ s: Seed?) -> String {
        guard let s else { return t("Others can't download it from you now.") }
        return Format.line(
            t("Uploaded {size}", ["size": Format.bytes(s.uploaded)]), t("ratio {ratio}", ["ratio": Format.number(s.ratio, digits: 2)]),
            s.speed > 0 ? Format.speed(s.speed) : nil
        )
    }
}
