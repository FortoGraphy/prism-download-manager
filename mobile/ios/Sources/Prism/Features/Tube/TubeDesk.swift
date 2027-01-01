import Foundation
import Observation
import PrismCore
import PrismShared
import SwiftUI

/// A page inside of Prism Tube, over its first one.
enum TubePlace: Hashable {
    /// `text` empty: the field and what was looked for before.
    case search(text: String, music: Bool)
    case channel(id: String, name: String)
    case artist(id: String, name: String)
    case list(id: String, title: String, kind: TubeListKind)
    /// One of the user's own playlists.
    case own(id: String, name: String)
    /// All of a shelf of the first page.
    case shelf(TubeShelf)
    case subscriptions
    /// Subscriptions from another app, and why there is no sign-in.
    case account
}

/// Where a list of videos comes from; each has its own call in the core.
enum TubeListKind: Hashable {
    case youtube, music, album
}

/// Prism Tube as a whole: which page is open, what the user follows and has watched, and what plays.
/// One for the app, because videos go on playing when the user leaves its pages.
@Observable
final class TubeDesk {
    static let shared = TubeDesk()

    /// The pages over the first one, the newest last.
    var places: [TubePlace] = []
    /// What the first page shows.
    var part = TubeScreen.Part.new
    /// The first page is on the screen's stack.
    @ObservationIgnored var isOpen = false

    private(set) var subscriptions: [TubeSubscription] = []
    private(set) var playlists: [TubeOwnPlaylist] = []
    /// Begun and not finished, the last one first.
    private(set) var started: [TubeWatched] = []
    private(set) var marks: [String: TubeMark] = [:]
    /// YouTube asks for a moment, or changed something: what the core says about it.
    private(set) var notice: Notice?
    private(set) var known = false

    @ObservationIgnored private var asked: Set<String> = []
    @ObservationIgnored private var asking: Task<Void, Never>?
    /// Videos that were opened here: their page is `WatchPage`.
    @ObservationIgnored private var ours: Set<String> = []
    @ObservationIgnored private var following: Task<Void, Never>?
    /// What was last offered to download, by the name it has in the lists.
    @ObservationIgnored private var offered: (id: String, title: String)?

    private var app: AppModel { .shared }
    var core: Core? { app.store.core }

    // ----- the library

    func follow() {
        guard following == nil else { return }
        following = Task { [weak self] in
            await self?.read()
            guard let events = self?.app.store.events() else { return }
            for await e in events {
                guard let self else { return }
                switch e {
                case .tubeChanged: await read()
                case .completed, .itemsRemoved: remark()
                default: break
                }
            }
        }
    }

    func read() async {
        guard let core = try? app.store.ready() else { return }
        notice = core.tubeNotice()
        if let s = try? await core.tubeSubscriptions() { subscriptions = s }
        if let p = try? await core.tubeOwnPlaylists() { playlists = p }
        if let h = try? await core.tubeHistory(search: nil, offset: 0, limit: 40) { started = Self.unfinished(h) }
        known = true
        remark()
    }

    /// Worth going on with: more than a moment was seen, and it isn't almost over.
    static func unfinished(_ history: [TubeWatched]) -> [TubeWatched] {
        Array(history.filter { !$0.watched && !$0.video.music && $0.position >= 15 }.prefix(12))
    }

    /// A row with this video is on the screen: what is known about it comes in a moment, for many
    /// rows at once.
    func want(_ id: String) {
        guard asked.insert(id).inserted else { return }
        ask()
    }

    private func remark() {
        guard !asked.isEmpty else { return }
        ask()
    }

    private func ask() {
        asking?.cancel()
        asking = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled, let self, let core else { return }
            let found = await core.tubeMarks(videoIds: Array(asked))
            let new = Dictionary(found.map { ($0.videoId, $0) }) { a, _ in a }
            if new != marks { marks = new }
        }
    }

    func isFollowed(_ channel: String) -> Bool { subscriptions.contains { $0.channelId == channel } }

    func follow(_ id: String, _ name: String, _ avatar: String?, on: Bool) async {
        guard let core else { return }
        if on {
            await app.actions.attempt { try await core.tubeSubscribe(channelId: id, name: name, avatar: avatar) }
        } else {
            let done = await app.actions.attempt { try await core.tubeUnsubscribe(channelId: id) }
            if done {
                app.notices.undo(t("{name} is no longer in your subscriptions", ["name": name]), icon: "user") { [weak self] in
                    await self?.follow(id, name, avatar, on: true)
                }
            }
        }
        await read()
    }

    func isLiked(_ id: String) async -> Bool {
        guard let core, let liked = playlists.first(where: { $0.kind == .liked }) else { return false }
        return await core.tubePlaylistsWith(videoId: id).contains(liked.id)
    }

    // ----- moving

    func open(_ place: TubePlace) {
        // The page of a video covers the others.
        if case .player? = app.nav.cover { return go(place) }
        // A second tap on the same row while the page is on its way.
        guard places.last != place else { return }
        if case .search = place { TubeSearchPage.anew() }
        places.append(place)
    }

    /// To a page of Prism Tube from anywhere: from the page of a video, or another tab.
    func go(_ place: TubePlace) {
        let nav = app.nav
        nav.uncover()
        nav.tab = .browser
        if nav.paths[.browser]?.contains(.tube) != true { nav.paths[.browser, default: []].append(.tube) }
        open(place)
    }

    func binding(_ depth: Int) -> Binding<TubePlace?> {
        Binding { [weak self] in
            guard let self, places.count > depth else { return nil }
            return places[depth]
        } set: { [weak self] new in
            guard let self, new == nil, places.count > depth else { return }
            places.removeSubrange(depth...)
        }
    }

    /// An address the browser or another app gave to Prism Tube.
    func open(url: String) async {
        if case .lookup(let link)? = tubeTarget(url: url) {
            await app.actions.attempt { [self] in
                guard let core else { return }
                show(try await core.tubeResolve(url: link))
            }
        } else if let target = tubeTarget(url: url) {
            show(target)
        }
    }

    private func show(_ target: TubeTarget) {
        switch target {
        case .video(let id, let start, _, _): play(TubeStored(id: id, title: "", channelId: nil, channelName: nil, duration: nil, thumbnail: "https://i.ytimg.com/vi/\(id)/hqdefault.jpg", music: false), start: start.map(Double.init))
        case .channel(let id, _): open(.channel(id: id, name: ""))
        case .playlist(let id): open(.list(id: id, title: "", kind: .youtube))
        case .album(let id): open(.list(id: id, title: "", kind: .album))
        case .search(let query, let music): open(.search(text: query, music: music))
        case .lookup: break
        }
    }

    func open(_ item: TubeItem, among list: [TubeItem] = []) {
        switch item {
        case .video(let v): play(tubeStoredVideo(video: v))
        case .song(let s): play(song: s, among: list)
        case .channel(let c): open(.channel(id: c.id, name: c.name))
        case .artist(let a): open(.artist(id: a.id, name: a.name))
        case .playlist(let p): open(.list(id: p.id, title: p.title, kind: p.kind == .album ? .album : .youtube))
        case .album(let a): open(.list(id: a.id, title: a.title, kind: .album))
        }
    }

    // ----- playing

    func has(_ id: String) -> Bool { ours.contains(id) }

    /// Plays it and opens its page. `queue`: the list it is in, which then goes on by itself.
    func play(_ video: TubeStored, queue: [TubeStored] = [], start: Double? = nil, page: Bool = true) {
        let list = queue.contains { $0.id == video.id } ? queue : [video]
        ours.formUnion(list.map(\.id))
        let player = Player.shared
        player.expand = { [weak self] in self?.showPage(of: $0.id) }
        if player.media?.id != video.id || player.state == .empty || list.count > 1 {
            let at = list.firstIndex { $0.id == video.id } ?? 0
            var all = list.map(media)
            all[at].start = start
            player.open(all, at: at, continues: list.count > 1 || autoplay)
        } else if let start {
            player.seek(to: start)
            player.play()
        } else if !player.isOn {
            player.play()
        }
        if page { showPage(of: video.id) }
    }

    /// A song with what goes well after it, as a radio does it.
    func play(song: TubeSong, among list: [TubeItem] = []) {
        let around = list.compactMap { if case .song(let s) = $0 { tubeStoredSong(song: s) } else { nil } }
        let mine = tubeStoredSong(song: song)
        play(mine, queue: around.count > 1 ? around : [])
        guard around.count <= 1, let core else { return }
        Task { [weak self] in
            guard let self, let mix = try? await core.tubeMusicQueue(songId: song.id), Player.shared.media?.id == song.id else { return }
            for case .song(let s) in mix.items where s.id != song.id { append(tubeStoredSong(song: s)) }
        }
    }

    /// Plays after what plays now and the rest of its list.
    func append(_ video: TubeStored) {
        guard !Player.shared.queue.contains(where: { $0.id == video.id }) else { return }
        ours.insert(video.id)
        Player.shared.append(media(video))
    }

    /// Plays right after what plays now.
    func next(_ video: TubeStored) {
        ours.insert(video.id)
        Player.shared.next(media(video))
    }

    var autoplay: Bool { app.store.settings?.mobile.tube.autoplay ?? false }

    private func showPage(of id: String) {
        let nav = app.nav
        if case .player(id) = nav.cover { return }
        nav.uncover()
        nav.cover = .player(id)
    }

    private func media(_ v: TubeStored) -> PlayerMedia {
        // The big picture of a video has black bars above and below; the small one hasn't.
        let picture = v.music ? v.thumbnail : v.thumbnail.replacingOccurrences(of: "/hqdefault.jpg", with: "/mqdefault.jpg")
        return PlayerMedia(
            id: v.id, title: v.title, detail: v.channelName, picture: picture, music: v.music,
            source: .stream { fresh in
                let core = try await AppModel.shared.store.ready()
                return try await core.tubePlay(videoId: v.id, caps: Player.caps, fresh: fresh)
            },
            heard: { [weak self] event in self?.heard(event, v) }
        )
    }

    private func heard(_ event: PlayerMedia.Event, _ v: TubeStored) {
        guard let core else { return }
        // Opened by its address, it has a name only after its page was read.
        guard !v.title.isEmpty else { return }
        switch event {
        case .position(let at, _): Task { await core.tubeSavePosition(video: v, position: UInt32(max(0, at))) }
        case .ended: Task { await core.tubeSavePosition(video: v, position: v.duration ?? UInt32(max(0, Player.shared.clock.length))) }
        case .failed: break
        }
    }

    /// The page of a video was read: its name for the history, chapters and parts to jump over.
    func learned(_ page: TubeVideoPage) {
        guard let core else { return }
        let player = Player.shared
        if let i = player.queue.firstIndex(where: { $0.id == page.id }), player.queue[i].title.isEmpty {
            var list = player.queue
            list[i] = media(page.stored)
            player.replace(queue: list)
        }
        let chapters = page.chapters.map { PlayerMedia.Chapter(start: Double($0.start), title: $0.title) }
        player.mark(page.id, chapters: chapters, skips: [])
        Task {
            let parts = await core.tubeSponsorParts(id: page.id)
            if !parts.isEmpty { player.mark(page.id, chapters: chapters, skips: Self.skips(parts)) }
        }
    }

    /// Parts that only mute or point somewhere aren't jumped over; those that overlap become one.
    static func skips(_ parts: [TubeSponsorPart]) -> [PlayerMedia.Skip] {
        var made: [PlayerMedia.Skip] = []
        for p in parts.filter({ $0.action == .skip && $0.end - $0.start > 0.5 }).sorted(by: { $0.start < $1.start }) {
            if let last = made.last, p.start <= last.end { made[made.count - 1].end = max(last.end, p.end) } else {
                made.append(.init(start: p.start, end: p.end, title: t("Sponsored part skipped")))
            }
        }
        return made
    }

    // ----- downloads and lists

    /// The offer to download over the page of a video. It is read whatever happens to the views of
    /// the sheet: an answer to a view that was made again would be lost.
    func offer(_ id: String, title: String) -> VideoForm {
        let form = VideoForm(url: tubeAddress(videoId: id), title: title.isEmpty ? nil : title, picture: "https://i.ytimg.com/vi/\(id)/hqdefault.jpg")
        Task { await form.open(app.store) }
        return form
    }

    func download(_ id: String, title: String) {
        offered = (id, title)
        app.nav.ask(.video(pageUrl: tubeAddress(videoId: id)))
    }

    func title(of id: String) -> String? { offered.flatMap { $0.id == id && !$0.title.isEmpty ? $0.title : nil } }

    /// The file of a downloaded video.
    func file(of id: String) -> String? {
        guard let mark = marks[id], mark.downloaded, let item = mark.itemId.flatMap(app.store.item), item.status == .completed, !item.trashed else { return nil }
        return item.id
    }

    func keepForLater(_ video: TubeStored) async {
        guard let core, let later = playlists.first(where: { $0.kind == .watchLater }) else { return }
        if await app.actions.attempt({ _ = try await core.tubeAddToPlaylist(id: later.id, videos: [video], position: 0) }) {
            app.notices.say(t("Added to Watch later"), icon: "clock")
        }
        await read()
    }
}

extension TubeVideoPage {
    var stored: TubeStored {
        TubeStored(id: id, title: title, channelId: channel?.id, channelName: channel?.name, duration: duration, thumbnail: thumbnail.large, music: false)
    }
}

extension View {
    /// The page one level deeper than this one. Each page of Prism Tube has it for the next.
    func tubePages(over depth: Int) -> some View { modifier(TubePages(depth: depth)) }
}

private struct TubePages: ViewModifier {
    let depth: Int
    func body(content: Content) -> some View {
        content.navigationDestination(item: TubeDesk.shared.binding(depth)) { TubePlaceView(place: $0, depth: depth + 1) }
    }
}

private struct TubePlaceView: View {
    let place: TubePlace
    let depth: Int

    var body: some View {
        SwiftUI.Group {
            switch place {
            case .search(let text, let music): TubeSearchPage(first: text, music: music)
            case .channel(let id, let name): TubeChannelView(id: id, name: name)
            case .artist(let id, let name): TubeArtistView(id: id, name: name)
            case .list(let id, let title, let kind): TubeListView(id: id, title: title, kind: kind)
            case .own(let id, let name): TubeOwnListView(id: id, name: name)
            case .shelf(let shelf): TubeShelfView(shelf: shelf)
            case .subscriptions: TubeSubscriptionsView()
            case .account: TubeAccountView()
            }
        }
        .pushedPage()
        .tubePages(over: depth)
    }
}
