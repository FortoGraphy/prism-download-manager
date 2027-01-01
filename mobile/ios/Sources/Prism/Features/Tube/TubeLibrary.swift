import PrismCore
import PrismShared
import SwiftUI

// The parts of the first page with the user's own things, and the pages behind them.

/// New songs, charts and lists for a mood.
struct TubeMusicPart: View {
    private let news = TubeNews.shared

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(news.music.prefix(TubePager.most), id: \.title) { TubeShelfRow(shelf: $0) }
            if news.music.isEmpty {
                if let problem = news.musicTrouble { ProblemState(problem: problem) { _ in await news.listen() } } else { TubeSkeleton(rows: 4) }
            }
        }
        .task { await news.listen() }
    }
}

struct TubePlaylistsPart: View {
    private let desk = TubeDesk.shared
    @State private var naming = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeader(t("Your playlists")) {
                ActionButton(t("New playlist"), icon: "plus", kind: .ghost, small: true) { naming = true }.padding(.vertical, -8).accessibilityIdentifier("tube.playlist.new")
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 320), spacing: 24)], alignment: .leading, spacing: 4) {
                ForEach(desk.playlists, id: \.id) { p in
                    TubePlaylistRow(title: p.shown, detail: Format.line(t("{count} videos", ["count": Int(p.count)]), p.duration > 0 ? Format.duration(p.duration) : nil), picture: p.thumbnails.first, icon: p.icon) {
                        desk.open(.own(id: p.id, name: p.shown))
                    }
                }
            }
            if desk.known, desk.playlists.isEmpty { EmptyState(t("No playlists yet")) }
        }
        .sheet(isPresented: $naming) { TubeNamePanel(title: t("New playlist"), button: t("Create")) { name in _ = try await desk.core?.tubeCreatePlaylist(name: name) } }
    }
}

extension TubeOwnPlaylist {
    var shown: String {
        switch kind {
        case .own: name
        case .watchLater: t("Watch later")
        case .liked: t("Liked")
        }
    }

    var icon: String {
        switch kind {
        case .own: "playlist"
        case .watchLater: "clock"
        case .liked: "star-filled"
        }
    }
}

/// Asks for the name of a playlist.
struct TubeNamePanel: View {
    let title: String
    let button: String
    var first = ""
    let save: (String) async throws -> Void
    @State private var name = ""
    @Environment(\.dismiss) private var dismiss
    @Environment(Actions.self) private var actions

    var body: some View {
        Panel(title) {
            Field(t("Name"), text: $name, done: { Task { await done() } })
        } footer: {
            ActionButton(button, wide: true) { await done() }.disabled(clean.isEmpty)
        }
        .onAppear { name = first }
    }

    private var clean: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func done() async {
        guard !clean.isEmpty else { return }
        if await actions.attempt({ try await save(clean) }) {
            await TubeDesk.shared.read()
            dismiss.forSure()
        }
    }
}

/// Which of the user's playlists a video is in.
struct TubeAddPanel: View {
    let video: TubeStored
    @State private var inside: Set<String> = []
    @State private var naming = false
    private let desk = TubeDesk.shared
    @Environment(Actions.self) private var actions

    var body: some View {
        Panel(t("Add to a playlist"), height: desk.playlists.count > 6 ? .half : .fit) {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(desk.playlists, id: \.id) { p in
                    let on = inside.contains(p.id)
                    Button { Task { await turn(p, !on) } } label: {
                        HStack(spacing: 14) {
                            IconTile(p.icon)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(p.shown).type(.strong).lineLimit(1)
                                Text(t("{count} videos", ["count": Int(p.count)])).type(.caption, digits: true).foregroundStyle(.secondary)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            CheckMark(on: on)
                        }
                        .frame(minHeight: Look.row)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(PressStyle(scale: 0.99))
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
                }
            }
        } footer: {
            ActionButton(t("New playlist"), icon: "plus", kind: .secondary, wide: true) { naming = true }
        }
        .task { if let core = desk.core { inside = Set(await core.tubePlaylistsWith(videoId: video.id)) } }
        .sheet(isPresented: $naming) {
            TubeNamePanel(title: t("New playlist"), button: t("Create")) { name in
                guard let core = desk.core else { return }
                let made = try await core.tubeCreatePlaylist(name: name)
                _ = try await core.tubeAddToPlaylist(id: made.id, videos: [video], position: nil)
                inside.insert(made.id)
            }
        }
    }

    private func turn(_ p: TubeOwnPlaylist, _ on: Bool) async {
        guard let core = desk.core else { return }
        if on { inside.insert(p.id) } else { inside.remove(p.id) }
        let done = await actions.attempt {
            if on { _ = try await core.tubeAddToPlaylist(id: p.id, videos: [video], position: nil) } else { _ = try await core.tubeRemoveFromPlaylist(id: p.id, videoIds: [video.id]) }
        }
        if !done { if on { inside.remove(p.id) } else { inside.insert(p.id) } }
        await desk.read()
    }
}

/// What was watched, the last one first.
struct TubeHistoryPart: View {
    @State private var list: [TubeWatched] = []
    @State private var read = false
    @State private var all = false
    @State private var ask: Confirmation?
    private let desk = TubeDesk.shared
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    private static let part: UInt32 = 60

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !read {
                TubeSkeleton(rows: 5)
            } else if list.isEmpty || Cleared.shared.hidden.contains(.watched) {
                EmptyState(t("Nothing watched yet"), text: store.settings?.mobile.tube.history == false ? t("Saving the watch history is turned off in Settings.") : t("Videos you watch will be here, so you can go on where you stopped."))
            } else {
                SectionHeader(t("History")) {
                    ActionButton(t("Clear"), kind: .ghost, small: true) {
                        Cleared.shared.clear(.watched, t("The watch history is empty now"), actions.notices) { [desk] in
                            try await desk.core?.tubeClearHistory()
                            (list, all) = ([], true)
                        }
                    }
                    .padding(.vertical, -8)
                }
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 320), spacing: 24)], alignment: .leading, spacing: 4) {
                    ForEach(list, id: \.video.id) { w in
                        TubeStoredRow(video: w.video, detail: Format.line(w.video.channelName, Format.ago(w.watchedAt)), remove: (t("Remove from history"), { forget(w) })) { desk.play(w.video) }
                            .task { if w.video.id == list.last?.video.id { await more() } }
                    }
                }
            }
        }
        // Also when it was cleared elsewhere.
        .task(id: Cleared.shared.rounds) { await again() }
        .confirmation($ask)
    }

    private func again() async {
        guard let core = desk.core else { return }
        list = (try? await core.tubeHistory(search: nil, offset: 0, limit: Self.part)) ?? []
        all = list.count < Int(Self.part)
        read = true
        await desk.read()
    }

    private func more() async {
        guard !all, let core = desk.core else { return }
        let new = (try? await core.tubeHistory(search: nil, offset: UInt32(list.count), limit: Self.part)) ?? []
        all = new.count < Int(Self.part)
        let known = Set(list.map(\.video.id))
        list += new.filter { !known.contains($0.video.id) }
    }

    private func forget(_ w: TubeWatched) {
        list.removeAll { $0.video.id == w.video.id }
        Task {
            await actions.attempt { try await desk.core?.tubeForgetVideo(videoId: w.video.id) }
            await desk.read()
        }
    }
}

/// Videos from YouTube that are in the phone: they play without the internet.
struct TubeDownloadedPart: View {
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    var body: some View {
        let items = store.listed.filter { $0.status == .completed && !$0.trashed && Self.isTube($0) }.sorted { ($0.finishedAt ?? 0) > ($1.finishedAt ?? 0) }
        if items.isEmpty {
            EmptyState(t("Nothing downloaded yet"), text: t("Videos you download from Prism Tube will play here without the internet."))
        } else {
            SectionHeader(t("{count} videos", ["count": items.count]))
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 320), spacing: 24)], alignment: .leading, spacing: 4) {
                ForEach(items, id: \.id) { item in
                    Button { nav.cover = .player(item.id) } label: {
                        HStack(alignment: .top, spacing: 13) {
                            Thumbnail(item, width: 146, height: 82)
                            VStack(alignment: .leading, spacing: 4) {
                                Text(item.title).type(.label).fontWeight(.semibold).lineLimit(2)
                                Text(Format.line(item.media?.quality, Format.bytes(item.size))).type(.caption, digits: true).foregroundStyle(theme.text2)
                            }
                            .multilineTextAlignment(.leading)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(.vertical, 7)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(PressStyle(scale: 0.99))
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isButton)
                }
            }
        }
    }

    static func isTube(_ item: Item) -> Bool {
        guard item.media != nil else { return false }
        let host = URL(string: item.media?.pageUrl ?? item.url)?.host()?.lowercased() ?? item.host.lowercased()
        return host == "youtu.be" || host == "youtube.com" || host.hasSuffix(".youtube.com")
    }
}

// ----- pages

struct TubeSubscriptionsView: View {
    @State private var search = ""
    private let desk = TubeDesk.shared

    var body: some View {
        let list = desk.subscriptions.filter { search.isEmpty || $0.name.localizedStandardContains(search) }
        Screen(width: 900) { EmptyView() } content: {
            if desk.subscriptions.isEmpty {
                EmptyState(t("No subscriptions yet"), text: t("Subscribe to channels here, or bring the ones you have on YouTube. Everything stays on this device."), button: (t("Bring subscriptions"), "import", { desk.open(.account) }))
            } else {
                if desk.subscriptions.count > 8 { SearchField(t("Search"), text: $search).padding(.bottom, 10) }
                LazyVStack(spacing: 2) {
                    ForEach(list, id: \.channelId) { s in
                        TubeChannelRow(id: s.channelId, name: s.name, avatar: s.avatar) { desk.open(.channel(id: s.channelId, name: s.name)) }
                    }
                }
                if list.isEmpty { EmptyState(t("No matches for “{search}”", ["search": search])) }
            }
        }
        .navigationTitle(t("Subscriptions"))
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) { IconButton("import", t("Bring your subscriptions"), kind: .bare) { desk.open(.account) } }
        }
    }
}

/// One of the user's own playlists.
struct TubeOwnListView: View {
    let id: String
    let name: String
    @State private var videos: [TubeStored]?
    @State private var problem: Problem?
    @State private var ask: Confirmation?
    @State private var naming = false
    private let desk = TubeDesk.shared
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss

    private var mine: TubeOwnPlaylist? { desk.playlists.first { $0.id == id } }

    var body: some View {
        Screen(width: 900) { EmptyView() } content: {
            if let videos {
                if videos.isEmpty {
                    EmptyState(t("This playlist is empty"), text: t("Add videos to it from their menu."))
                } else {
                    TubeListButtons(videos: videos, count: videos.count)
                    LazyVStack(spacing: 2) {
                        ForEach(videos, id: \.id) { v in
                            TubeStoredRow(video: v, remove: (t("Remove from the playlist"), { remove(v) })) { desk.play(v, queue: videos) }
                        }
                    }
                }
            } else if let problem {
                ProblemState(problem: problem) { _ in await read() }
            } else {
                TubeSkeleton(rows: 5)
            }
        }
        .navigationTitle(mine?.shown ?? name)
        .toolbar {
            if mine?.kind == .own {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        MenuItem(t("Rename"), icon: "rename") { naming = true }
                        MenuItem(t("Delete the playlist"), icon: "trash", role: .destructive) { delete() }
                    } label: { IconPlate(icon: "more", kind: .bare) }
                    .accessibilityLabel(t("More"))
                }
            }
        }
        .task(id: mine?.updatedAt) { await read() }
        .sheet(isPresented: $naming) { TubeNamePanel(title: t("Rename"), button: t("Save"), first: mine?.name ?? name) { new in try await desk.core?.tubeRenamePlaylist(id: id, name: new) } }
    }

    private func read() async {
        guard let core = desk.core else { return }
        do {
            videos = try await core.tubeOwnPlaylistVideos(id: id)
            problem = nil
        } catch { problem = Problem(error) }
    }

    private func remove(_ v: TubeStored) {
        let at = videos?.firstIndex { $0.id == v.id }
        videos?.removeAll { $0.id == v.id }
        Task {
            guard let core = desk.core, await actions.attempt({ _ = try await core.tubeRemoveFromPlaylist(id: id, videoIds: [v.id]) }) else { return await read() }
            await desk.read()
            actions.notices.undo(t("Removed from the playlist")) {
                await actions.attempt { _ = try await core.tubeAddToPlaylist(id: id, videos: [v], position: at.map(UInt32.init)) }
                await desk.read()
                await read()
            }
        }
    }

    private func delete() {
        Task {
            guard let core = desk.core, await actions.attempt({ try await core.tubeDeletePlaylist(id: id) }) else { return }
            dismiss()
            await desk.read()
            actions.notices.undo(t("The playlist was deleted")) {
                await actions.attempt { try await core.tubeRestorePlaylist(id: id) }
                await desk.read()
            }
        }
    }
}

/// Play and mix, over a list.
struct TubeListButtons: View {
    let videos: [TubeStored]
    let count: Int
    /// Offers the whole list for download.
    var link: String?
    @Environment(Navigation.self) private var nav
    private let desk = TubeDesk.shared

    var body: some View {
        HStack(spacing: 10) {
            ActionButton(t("Play all"), icon: "play", small: true, wide: true) {
                if let first = videos.first { desk.play(first, queue: videos) }
            }
            .accessibilityIdentifier("tube.play")
            ActionButton(t("Shuffle"), icon: "shuffle", kind: .secondary, small: true, wide: true) {
                let mixed = videos.shuffled()
                if let first = mixed.first { desk.play(first, queue: mixed) }
            }
            if let link { IconButton("download", t("Download playlist")) { nav.ask(.video(pageUrl: link)) } }
        }
        .disabled(videos.isEmpty)
        .padding(.vertical, 12)
    }
}

/// Why there is no signing in, and how the subscriptions get here without it.
struct TubeAccountView: View {
    @Environment(\.theme) private var theme

    var body: some View {
        Inside().settingJobs()
    }

    private struct Inside: View {
        @Environment(SettingJobs.self) private var jobs
        @Environment(\.theme) private var theme
        private let desk = TubeDesk.shared

        var body: some View {
            Screen(width: 640) { EmptyView() } content: {
                Text(t("Prism Tube works without an account: subscriptions, playlists and the history stay on this device."))
                    .type(.body).foregroundStyle(theme.text2).fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 4)
                SectionHeader(t("From YouTube"))
                Card(padding: 18) {
                    VStack(alignment: .leading, spacing: 18) {
                        step(1, t("Open Google Takeout"), t("Google packs your data for you there. It opens in Safari, where you are signed in.")) {
                            ActionButton(t("Open Takeout"), icon: "external", kind: .secondary, small: true) {
                                if let url = URL(string: "https://takeout.google.com/settings/takeout/custom/youtube") { await UIApplication.shared.open(url) }
                            }
                        }
                        step(2, t("Pick only what you want"), t("Under YouTube choose subscriptions, and playlists if you like. Then create the export.")) { EmptyView() }
                        step(3, t("Download the ZIP"), t("Google sends an email when it is ready, usually in a few minutes. Save the file to Files.")) { EmptyView() }
                        step(4, t("Choose the file here"), t("The ZIP as it is, nothing has to be unpacked.")) {
                            ActionButton(t("Choose a file"), icon: "import", small: true) { await jobs.run(.importTube) }.accessibilityIdentifier("tube.import")
                        }
                    }
                }
                SectionHeader(t("From another app"))
                Card {
                    ListRow(t("NewPipe, FreeTube, OPML or Prism"), detail: t("Export your subscriptions in that app and choose the file. In NewPipe it is under Subscriptions, in the menu."), icon: "import", action: { Task { await jobs.run(.importTube) } })
                }
                if !desk.subscriptions.isEmpty {
                    SectionHeader(t("Take them with you"))
                    Card {
                        ListRow(t("Export"), detail: t("{count} subscriptions", ["count": desk.subscriptions.count]), icon: "upload", action: { Task { await jobs.run(.exportTube) } })
                    }
                }
                SectionHeader(t("Do I need an account?"))
                Card {
                    Text(t("No. Prism Tube works without one, so what you watch here isn't linked to your account and doesn't show up on YouTube. If you want YouTube with your account, you can sign in to it in Prism Browser.")).type(.label).foregroundStyle(theme.text2)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .navigationTitle(t("Your subscriptions"))
        }

        private func step(_ n: Int, _ title: String, _ text: String, @ViewBuilder button: () -> some View) -> some View {
            HStack(alignment: .top, spacing: 14) {
                Text("\(n)").type(.label, digits: true).fontWeight(.bold).foregroundStyle(theme.onSolid)
                    .frame(width: 28, height: 28).background(theme.ray(n - 1), in: Circle())
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(title).type(.strong)
                    Text(text).type(.label).foregroundStyle(theme.text2).fixedSize(horizontal: false, vertical: true)
                    button().padding(.top, 6)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 3)
            }
        }
    }
}
