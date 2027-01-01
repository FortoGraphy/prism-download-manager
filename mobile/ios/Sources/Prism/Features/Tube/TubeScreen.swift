import PrismCore
import PrismShared
import SwiftUI

/// The first page of Prism Tube: what to watch now, music, the user's channels and lists, what was
/// watched and what is in the phone. The same parts in the same order as on Android.
struct TubeScreen: View {
    enum Part: String, CaseIterable {
        case new, music, subscriptions, playlists, history, downloaded

        var title: String {
            switch self {
            case .new: t("Home")
            case .music: t("Music")
            case .subscriptions: t("Subscriptions")
            case .playlists: t("Playlists")
            case .history: t("History")
            case .downloaded: t("Downloaded")
            }
        }

        var icon: String {
            switch self {
            case .new: "home"
            case .music: "music"
            case .subscriptions: "user"
            case .playlists: "playlist"
            case .history: "history"
            case .downloaded: "download"
            }
        }
    }

    private let desk = TubeDesk.shared
    /// Kept while Prism runs; a new start is at Home.
    private var part: Part { desk.part }
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room

    var body: some View {
        Screen(width: 1080) { EmptyView() } content: {
            VStack(alignment: .leading, spacing: 14) {
                TubeSearchPlate { desk.open(.search(text: "", music: part == .music)) }
                TubeChips {
                    ForEach(Part.allCases, id: \.self) { p in
                        Chip(p.title, icon: p.icon, on: part == p) { desk.part = p }.accessibilityIdentifier("tube.part.\(p.rawValue)")
                    }
                }
                if let notice = desk.notice { TubeNotice(notice: notice) }
            }
            .padding(.bottom, 4)
            switch part {
            case .new: TubeNewPart { desk.part = $0 }
            case .music: TubeMusicPart()
            case .subscriptions: TubeSubscriptionsPart()
            case .playlists: TubePlaylistsPart()
            case .history: TubeHistoryPart()
            case .downloaded: TubeDownloadedPart()
            }
        }
        .navigationTitle(t("Prism Tube"))
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    MenuItem(t("Bring your subscriptions"), icon: "import") { desk.open(.account) }
                    MenuItem(t("Settings"), icon: "settings") { nav.push(.settings("prismTube")) }
                } label: {
                    IconPlate(icon: "more", kind: .bare)
                }
                .accessibilityLabel(t("More"))
                .accessibilityIdentifier("tube.menu")
            }
        }
        .tubePages(over: 0)
        .onAppear { opened() }
        .onChange(of: BrowserModel.shared.forTube) { take() }
    }

    private func opened() {
        desk.follow()
        take()
    }

    private func take() {
        guard let url = BrowserModel.shared.forTube else { return }
        BrowserModel.shared.forTube = nil
        desk.places = []
        Task { await desk.open(url: url) }
    }
}

/// Looks like the field for searching and opens its page.
struct TubeSearchPlate: View {
    let open: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: open) {
            HStack(spacing: 11) {
                Icon("search", size: 20)
                Text(t("Search videos, music and channels")).type(.body).lineLimit(1).minimumScaleFactor(0.8)
                Spacer(minLength: 0)
            }
            .foregroundStyle(theme.text2)
            .padding(.horizontal, 17)
            .frame(minHeight: 50)
            .glassCapsule()
            .contentShape(Capsule())
        }
        .buttonStyle(PressStyle(glass: true))
        .accessibilityIdentifier("tube.search")
    }
}

/// What the core says about YouTube or the library, with the button that helps.
struct TubeNotice: View {
    let notice: Notice
    @Environment(\.theme) private var theme
    @Environment(Actions.self) private var actions
    private let desk = TubeDesk.shared

    var body: some View {
        Card(padding: 14) {
            HStack(alignment: .top, spacing: 12) {
                Icon("warning", size: 21).foregroundStyle(theme.warning)
                VStack(alignment: .leading, spacing: 8) {
                    Text(t(notice.text)).type(.label)
                    if let button = notice.fix.button {
                        ActionButton(button.title, icon: button.icon, kind: .secondary, small: true) {
                            await actions.attempt { _ = try await desk.core?.tubeReopen() }
                            await desk.read()
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

// ----- new

/// What to watch now: what was begun, a few of the newest, then what is worth seeing. All of the
/// newest is under "Subscriptions".
struct TubeNewPart: View {
    let to: (TubeScreen.Part) -> Void
    private let desk = TubeDesk.shared
    private let news = TubeNews.shared
    @Environment(\.room) private var room

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            AccountCard()
            if !desk.started.isEmpty {
                SectionHeader(t("Continue watching")) { ActionButton(t("History"), kind: .ghost, small: true) { to(.history) }.padding(.vertical, -8) }
                TubeStrip(items: desk.started, width: 230) { w in TubeStartedCard(watched: w) }
            }
            if desk.known {
                if desk.subscriptions.isEmpty {
                    TubeWelcome().padding(.top, 18)
                } else {
                    newest
                }
                discover
            } else {
                TubeSkeleton()
            }
        }
        .task(id: desk.known) { if desk.known { await news.start() } }
        .onChange(of: desk.subscriptions.count) { Task { await news.refresh(false) } }
    }

    @ViewBuilder private var newest: some View {
        SectionHeader(t("New from your subscriptions")) { ActionButton(t("Show all"), kind: .ghost, small: true) { to(.subscriptions) }.padding(.vertical, -8) }
        TubeFeed(most: room.kind == .narrow ? 5 : 8)
    }

    @ViewBuilder private var discover: some View {
        if !news.picks.isEmpty {
            TubeShelfRow(shelf: TubeShelf(title: t("Recommended for you"), items: news.picks.map(TubeItem.video), next: nil))
        }
        ForEach(news.shelves, id: \.title) { TubeShelfRow(shelf: $0) }
        if news.looking || !news.asked { TubeSkeleton() } else if news.shelves.isEmpty, let problem = news.trouble, news.feed.isEmpty {
            ProblemState(problem: problem) { _ in await news.look() }
        }
    }
}

/// The newest videos of the subscriptions. `most`: only the first ones.
struct TubeFeed: View {
    var most: Int?
    private let news = TubeNews.shared

    var body: some View {
        if let problem = news.problem, news.feed.isEmpty {
            ProblemState(problem: problem) { _ in await news.refresh(true) }
        } else if news.feed.isEmpty {
            if news.reading { TubeSkeleton() } else { Text(t("The channels you subscribe to have no videos yet.")).type(.body).foregroundStyle(.secondary) }
        } else {
            TubeFeedGrid(videos: Array(news.feed.prefix(most ?? news.shown)))
            if most == nil, news.feed.count > news.shown {
                ActionButton(t("Show more"), kind: .secondary, wide: true) { news.shown += 12 }.padding(.top, 16)
            }
        }
    }
}

/// The channels the user follows and their newest videos.
struct TubeSubscriptionsPart: View {
    private let desk = TubeDesk.shared
    private let news = TubeNews.shared
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            if !desk.known {
                TubeSkeleton()
            } else if desk.subscriptions.isEmpty {
                EmptyState(t("No subscriptions yet"), text: t("Subscribe on the page of any channel, or bring what you have on YouTube."), button: (t("Import from YouTube"), "import", { desk.open(.account) }))
            } else {
                channels
                SectionHeader(t("Newest videos")) {
                    if news.reading { ProgressView().controlSize(.small) } else { IconButton("retry", t("Refresh"), kind: .bare, size: 20) { await news.refresh(true) }.padding(.vertical, -10) }
                }
                TubeFeed()
            }
        }
        .task(id: desk.known) { if desk.known { await news.start() } }
        .onChange(of: desk.subscriptions.count) { Task { await news.refresh(false) } }
    }

    private var channels: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeader(t("Your subscriptions")) {
                ActionButton(t("Show all"), kind: .ghost, small: true) { desk.open(.subscriptions) }.padding(.vertical, -8)
            }
            Sideways {
                HStack(alignment: .top, spacing: 6) {
                    ForEach(desk.subscriptions.prefix(40), id: \.channelId) { s in
                        Button { desk.open(.channel(id: s.channelId, name: s.name)) } label: {
                            under(s.name) { TubeAvatar(name: s.name, picture: s.avatar, side: 58) }
                        }
                        .buttonStyle(PressStyle())
                        .accessibilityLabel(t("Channel {name}", ["name": s.name]))
                    }
                    // Who follows somebody here may still want to bring the rest from YouTube.
                    Button { desk.open(.account) } label: {
                        under(t("Import")) { Icon("import", size: 24, grows: false).foregroundStyle(theme.accent).frame(width: 58, height: 58).background(theme.selected, in: Circle()) }
                    }
                    .buttonStyle(PressStyle())
                }
                .padding(.horizontal, room.margin - 13)
            }
            .padding(.horizontal, -room.margin)
        }
    }

    private func under(_ name: String, @ViewBuilder _ picture: () -> some View) -> some View {
        VStack(spacing: 7) {
            picture()
            Text(name).type(.tiny).lineLimit(2).multilineTextAlignment(.center).frame(width: 78)
        }
        .frame(width: 84)
        .contentShape(Rectangle())
    }
}

/// What the first page shows, kept while the user is elsewhere.
@Observable
final class TubeNews {
    static let shared = TubeNews()
    private(set) var feed: [TubeVideo] = []
    private(set) var picks: [TubeVideo] = []
    private(set) var shelves: [TubeShelf] = []
    private(set) var music: [TubeShelf] = []
    private(set) var problem: Problem?
    private(set) var trouble: Problem?
    private(set) var musicTrouble: Problem?
    private(set) var reading = false
    private(set) var looking = false
    /// It has begun to look. Before that nothing is known either, and the screen says that it loads.
    private(set) var asked = false
    private(set) var listening = false
    var shown = 7
    @ObservationIgnored private var at = Date.distantPast

    private var core: Core? { TubeDesk.shared.core }

    func start() async {
        if feed.isEmpty, let core { feed = await core.tubeSavedFeed() }
        guard Date().timeIntervalSince(at) > 900 else { return }
        at = Date()
        async let a: Void = refresh(false)
        async let b: Void = look()
        _ = await (a, b)
        // Without a connection: the next time it tries again.
        if trouble != nil || problem != nil { at = .distantPast }
    }

    func refresh(_ hard: Bool) async {
        guard let core, !reading else { return }
        guard !TubeDesk.shared.subscriptions.isEmpty else {
            feed = []
            return
        }
        reading = true
        defer { reading = false }
        problem = nil
        do {
            let new = try await core.tubeFeed(group: nil, refresh: hard)
            // Shorts only repeat what the channels have as videos.
            feed = new.videos.filter { $0.kind != .short }
            problem = new.problem.map { Problem(text: $0.text, fix: $0.fix) }
        } catch {
            problem = Problem(error)
        }
    }

    /// Things to see for everybody. One page after another: the first ones are on the screen soon.
    func look() async {
        guard let core, !looking else { return }
        looking = true
        asked = true
        defer { looking = false }
        trouble = nil
        if let found = try? await core.tubeRecommendations(exclude: feed.map(\.id)) { picks = Array(found.prefix(16)) }
        var made: [TubeShelf] = []
        for page in [TubeDiscover.musicExplore, .sports, .live] {
            do {
                let some = try await core.tubeDiscover(page: page).filter { $0.items.contains { if case .video = $0 { true } else { false } } }
                made += some.prefix(TubePager.most > 4 ? 2 : 1).filter { new in !made.contains { $0.title == new.title } }
                shelves = made
            } catch {
                if made.isEmpty { trouble = Problem(error) }
            }
        }
    }

    func listen() async {
        guard let core, !listening, music.isEmpty else { return }
        listening = true
        defer { listening = false }
        musicTrouble = nil
        do {
            var made = try await core.tubeDiscover(page: .music)
            music = made
            if let charts = try? await core.tubeDiscover(page: .musicCharts) {
                made += charts.filter { new in !made.contains { $0.title == new.title } }
                music = made
            }
        } catch {
            musicTrouble = Problem(error)
        }
    }
}

/// The first video big, the others as rows; on wide windows cards beside each other.
struct TubeFeedGrid: View {
    let videos: [TubeVideo]
    @Environment(\.room) private var room

    var body: some View {
        if room.kind == .narrow, !room.low {
            LazyVStack(alignment: .leading, spacing: 4) {
                ForEach(videos, id: \.id) { v in
                    if v.id == videos.first?.id {
                        TubeVideoCard(video: v) { TubeDesk.shared.open(.video(v)) }.padding(.bottom, 14)
                    } else {
                        TubeVideoRow(video: v) { TubeDesk.shared.open(.video(v)) }
                    }
                }
            }
        } else {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 270), spacing: 18, alignment: .top)], alignment: .leading, spacing: 24) {
                ForEach(videos, id: \.id) { v in TubeVideoCard(video: v) { TubeDesk.shared.open(.video(v)) } }
            }
        }
    }
}

/// No subscriptions yet: how to get them, in one card.
struct TubeWelcome: View {
    @Environment(\.theme) private var theme
    private let desk = TubeDesk.shared

    var body: some View {
        Card(padding: 20) {
            VStack(alignment: .leading, spacing: 16) {
                HStack(alignment: .top, spacing: 16) {
                    PrismMark(size: 52, white: theme.dark)
                    VStack(alignment: .leading, spacing: 5) {
                        Text(t("Your channels, without an account")).type(.headline)
                        Text(t("Subscribe to channels here, or bring the ones you have on YouTube. Everything stays on this device.")).type(.label).foregroundStyle(theme.text2)
                    }
                }
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 10) { buttons }
                    VStack(spacing: 10) { buttons }
                }
            }
        }
    }

    @ViewBuilder private var buttons: some View {
        ActionButton(t("Bring subscriptions"), small: true, wide: true) { desk.open(.account) }.accessibilityIdentifier("tube.account")
        ActionButton(t("Find channels"), kind: .secondary, small: true, wide: true) { desk.open(.search(text: "", music: false)) }
    }
}

// ----- shelves

/// Cards in a row that goes on to the edges of the screen.
struct TubeStrip<Item, Card: View>: View {
    let items: [(key: String, item: Item)]
    let width: CGFloat
    @ViewBuilder let card: (Item) -> Card
    @Environment(\.room) private var room

    var body: some View {
        Sideways {
            HStack(alignment: .top, spacing: 14) {
                ForEach(items, id: \.key) { card($0.item).frame(width: width) }
            }
            .padding(.horizontal, room.margin)
            .padding(.bottom, 2)
        }
        .padding(.horizontal, -room.margin)
    }
}

extension TubeStrip where Item == TubeWatched {
    init(items: [TubeWatched], width: CGFloat, @ViewBuilder card: @escaping (TubeWatched) -> Card) {
        self.init(items: items.map { ($0.video.id, $0) }, width: width, card: card)
    }
}

struct TubeShelfRow: View {
    let shelf: TubeShelf
    private let desk = TubeDesk.shared

    var body: some View {
        if !shelf.items.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                SectionHeader(shelf.title) {
                    if shelf.items.count > 3 { ActionButton(t("Show all"), kind: .ghost, small: true) { desk.open(.shelf(shelf)) }.padding(.vertical, -8) }
                }
                TubeStrip(items: shelf.items.prefix(min(16, TubePager.most)).map { ($0.key, $0) }, width: wide ? 230 : 148) { TubeShelfCard(item: $0, all: shelf.items) }
            }
        }
    }

    private var wide: Bool { if case .video = shelf.items.first { true } else { false } }
}

/// A small card of a shelf: a picture and two lines.
struct TubeShelfCard: View {
    let item: TubeItem
    let all: [TubeItem]
    @Environment(\.theme) private var theme

    var body: some View {
        Button { TubeDesk.shared.open(item, among: all) } label: {
            VStack(alignment: .leading, spacing: 9) {
                picture
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).type(.label).fontWeight(.semibold).lineLimit(2)
                    Text(detail).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(2)
                }
                .multilineTextAlignment(round ? .center : .leading)
                .frame(maxWidth: .infinity, alignment: round ? .center : .leading)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.98))
        .accessibilityElement()
        .accessibilityLabel(Format.line(title, detail))
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("tube.card")
    }

    private var round: Bool {
        switch item {
        case .channel, .artist: true
        default: false
        }
    }

    @ViewBuilder private var picture: some View {
        switch item {
        case .video(let v): TubeThumb(id: v.id, picture: v.thumbnail.large, duration: v.duration, kind: v.kind, side: 230, radius: 18)
        case .song(let s): cover(s.thumbnail.large, "music-note")
        case .album(let a): cover(a.thumbnail.large, "music")
        case .playlist(let p): cover(p.thumbnail.large, "playlist")
        case .channel(let c): TubeAvatar(name: c.name, picture: c.avatar?.large, side: 124).frame(maxWidth: .infinity)
        case .artist(let a): TubeAvatar(name: a.name, picture: a.thumbnail.large, side: 124).frame(maxWidth: .infinity)
        }
    }

    private func cover(_ source: String, _ icon: String) -> some View {
        let shape = RoundedRectangle(cornerRadius: 18, style: .continuous)
        return WebPicture(source: source, side: 148, icon: icon, tint: "type-audio").aspectRatio(1, contentMode: .fit).clipShape(shape).overlay(shape.strokeBorder(theme.border, lineWidth: 1))
    }

    private var title: String {
        switch item {
        case .video(let v): v.title
        case .song(let s): s.title
        case .album(let a): a.title
        case .playlist(let p): p.title
        case .channel(let c): c.name
        case .artist(let a): a.name
        }
    }

    private var detail: String {
        switch item {
        case .video(let v): Format.line(v.channel?.name, v.facts)
        case .song(let s): s.artists.map(\.name).joined(separator: ", ")
        case .album(let a): Format.line(a.artists.map(\.name).joined(separator: ", "), a.year)
        case .playlist(let p): Format.line(p.channel?.name, p.countText)
        case .channel(let c): c.subscribersText ?? ""
        case .artist(let a): a.audienceText ?? t("Artist")
        }
    }
}

struct TubeStartedCard: View {
    let watched: TubeWatched
    @Environment(\.theme) private var theme

    var body: some View {
        Button { TubeDesk.shared.play(watched.video) } label: {
            VStack(alignment: .leading, spacing: 9) {
                TubeThumb(id: watched.video.id, picture: watched.video.thumbnail, duration: watched.video.duration, side: 230, radius: 18)
                VStack(alignment: .leading, spacing: 3) {
                    Text(watched.video.title).type(.label).fontWeight(.semibold).lineLimit(2)
                    Text(left).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(1)
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.98))
        .accessibilityElement()
        .accessibilityLabel(Format.line(watched.video.title, left))
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("tube.started")
    }

    private var left: String {
        guard let all = watched.video.duration, all > watched.position else { return watched.video.channelName ?? "" }
        return Format.line(watched.video.channelName, t("{time} left", ["time": Format.eta(UInt64(all - watched.position))]))
    }
}

/// The future shape of videos while they are on their way.
struct TubeSkeleton: View {
    var rows = 3
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(0..<rows, id: \.self) { n in
                HStack(alignment: .top, spacing: 13) {
                    RoundedRectangle(cornerRadius: 14, style: .continuous).fill(theme.well).frame(width: 146, height: 82)
                    VStack(alignment: .leading, spacing: 10) {
                        Capsule().fill(theme.well).frame(height: 12)
                        Capsule().fill(theme.well).frame(width: [120, 90, 140][n % 3], height: 12)
                        Capsule().fill(theme.well).frame(width: 80, height: 9)
                    }
                    .padding(.top, 5)
                }
            }
        }
        .padding(.top, 14)
        .breathing(0.5)
        .accessibilityElement()
        .accessibilityLabel(t("Loading…"))
    }
}

/// Everything of a shelf.
struct TubeShelfView: View {
    let shelf: TubeShelf
    @State private var pager: TubePager

    init(shelf: TubeShelf) {
        self.shelf = shelf
        _pager = State(initialValue: TubePager(items: shelf.items, next: shelf.next))
    }

    var body: some View {
        Screen(width: 1080) { EmptyView() } content: { TubeItems(pager: pager) }.navigationTitle(shelf.title)
    }
}
