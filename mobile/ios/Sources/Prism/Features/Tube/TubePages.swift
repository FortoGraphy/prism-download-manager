import PrismCore
import PrismShared
import SwiftUI

/// A channel: who it is, and its videos, streams and playlists.
struct TubeChannelView: View {
    let id: String
    let name: String
    @State private var page: TubeChannelPage?
    @State private var tab = TubeChannelTab.videos
    @State private var pager = TubePager()
    @State private var problem: Problem?
    @State private var loading = true
    /// What the list is the answer to.
    @State private var done: Turn?
    @State private var again = 0
    private let desk = TubeDesk.shared
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @Environment(PrismStore.self) private var store

    private struct Turn: Equatable {
        var tab: TubeChannelTab
        var again: Int
    }

    var body: some View {
        Screen(width: 1080) { EmptyView() } content: {
            if let page {
                head(page)
                if page.tabs.count > 1 {
                    TubeChips {
                        ForEach(page.tabs.filter { $0 != .home }, id: \.self) { x in Chip(title(x), on: tab == x) { tab = x } }
                    }
                    .padding(.top, 18).padding(.bottom, 8)
                }
            }
            if let problem, pager.items.isEmpty {
                ProblemState(problem: problem) { _ in again += 1 }
            } else if loading {
                TubeSkeleton(rows: 5)
            } else if pager.items.isEmpty {
                EmptyState(t("Nothing is here"))
            } else {
                TubeItems(pager: pager, own: true)
            }
        }
        .navigationTitle(page?.channel.name ?? name)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                if let link = URL(string: "https://www.youtube.com/channel/\(id)") {
                    ShareLink(item: link) { IconPlate(icon: "share-up", kind: .bare) }.accessibilityLabel(t("Share"))
                }
            }
        }
        .task(id: Turn(tab: tab, again: again)) { await read() }
    }

    private func head(_ page: TubeChannelPage) -> some View {
        let c = page.channel
        return VStack(alignment: .leading, spacing: 16) {
            if let banner = page.banner {
                let shape = RoundedRectangle(cornerRadius: Look.card, style: .continuous)
                WebPicture(source: banner.large, side: 700, icon: "user").aspectRatio(5.2, contentMode: .fit).clipShape(shape).overlay(shape.strokeBorder(theme.border, lineWidth: 1))
            }
            HStack(spacing: 14) {
                TubeAvatar(name: c.name, picture: c.avatar?.large, side: 68)
                VStack(alignment: .leading, spacing: 3) {
                    if let handle = c.handle { Text(handle).type(.strong).lineLimit(1) }
                    Text(Format.line(c.subscribersText, page.videoCountText)).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
                TubeFollowButton(id: c.id, name: c.name, avatar: c.avatar?.large)
            }
            if let text = c.description, !text.isEmpty { TubeMoreText(text: text, lines: 2) }
        }
    }

    private func title(_ tab: TubeChannelTab) -> String {
        switch tab {
        case .home: t("Home")
        case .videos: t("Videos")
        case .shorts: t("Shorts")
        case .live: t("Live streams")
        case .playlists: t("Playlists")
        }
    }

    private func read() async {
        let turn = Turn(tab: tab, again: again)
        // Back from a video or a playlist: the list is as it was left.
        guard turn != done else { return }
        done = nil
        loading = true
        problem = nil
        do {
            let new = try await store.ready().tubeChannel(id: id, tab: tab)
            guard !Task.isCancelled else { return }
            // Its avatar is new now and then; the row of subscriptions shows the one saved here.
            page = new
            pager = TubePager(items: new.items, next: new.next)
            done = turn
        } catch {
            guard !Task.isCancelled else { return }
            problem = Problem(error)
            pager = TubePager()
        }
        loading = false
    }
}

/// A musician: songs, albums and what is similar.
struct TubeArtistView: View {
    let id: String
    let name: String
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        Screen(width: 1080) { EmptyView() } content: {
            Loading(id: id) { try await store.ready().tubeArtist(id: id) } content: { page in
                HStack(spacing: 16) {
                    TubeAvatar(name: page.artist.name, picture: page.artist.thumbnail.large, side: 92)
                    VStack(alignment: .leading, spacing: 10) {
                        if let text = page.artist.audienceText { Text(text).type(.label, digits: true).foregroundStyle(theme.text2) }
                        TubeFollowButton(id: page.artist.id, name: page.artist.name, avatar: page.artist.thumbnail.large)
                    }
                }
                ForEach(page.shelves, id: \.title) { shelf in
                    if case .song = shelf.items.first {
                        SectionHeader(shelf.title)
                        ForEach(shelf.items.prefix(6), id: \.key) { TubeItemView(item: $0, all: shelf.items) }
                    } else {
                        TubeShelfRow(shelf: shelf)
                    }
                }
                if let text = page.description, !text.isEmpty {
                    SectionHeader(t("About"))
                    TubeMoreText(text: text, lines: 4)
                }
            } skeleton: { TubeSkeleton(rows: 5) }
        }
        .navigationTitle(name)
    }
}

/// A playlist, a mix or an album.
struct TubeListView: View {
    let id: String
    let title: String
    let kind: TubeListKind
    @State private var head: Head?
    @State private var pager = TubePager()
    @State private var problem: Problem?
    @State private var again = 0
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    private struct Head {
        var title: String
        var detail: String
        var text: String?
        var picture: String
        var link: String?
    }

    var body: some View {
        Screen(width: 900) { EmptyView() } content: {
            if let head {
                HStack(alignment: .top, spacing: 16) {
                    TubeStack(picture: head.picture, width: kind == .album ? 112 : 150, square: kind == .album)
                    VStack(alignment: .leading, spacing: 5) {
                        Text(head.title).type(.headline).lineLimit(3)
                        Text(head.detail).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(3)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityElement(children: .combine)
                }
                .padding(.top, 4)
                TubeListButtons(videos: pager.items.compactMap(\.stored), count: pager.items.count, link: head.link)
                if let text = head.text, !text.isEmpty { TubeMoreText(text: text, lines: 2).padding(.bottom, 10) }
                TubeItems(pager: pager, asQueue: true)
            } else if let problem {
                ProblemState(problem: problem) { _ in again += 1 }
            } else {
                TubeSkeleton(rows: 6)
            }
        }
        .navigationTitle(kind == .album ? t("Album") : t("Playlist"))
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                if let link = head?.link.flatMap(URL.init) { ShareLink(item: link) { IconPlate(icon: "share-up", kind: .bare) }.accessibilityLabel(t("Share")) }
            }
        }
        .task(id: again) { await read() }
    }

    /// Lists YouTube Music makes itself are only there. Anybody else's are in both.
    private static func playlist(_ id: String, _ kind: TubeListKind, _ core: Core) async throws -> TubePlaylistPage {
        if kind == .music || ["RDCLAK", "RDTMAK", "RDAMPL", "OLAK5uy"].contains(where: { id.hasPrefix($0) || id.hasPrefix("VL" + $0) }) { return try await core.tubeMusicPlaylist(id: id) }
        return try await core.tubePlaylist(id: id)
    }

    private func read() async {
        guard head == nil else { return }
        problem = nil
        do {
            let core = try store.ready()
            if kind == .album {
                let a = try await core.tubeAlbum(id: id)
                pager = TubePager(items: a.songs.map(TubeItem.song))
                head = Head(
                    title: a.album.title, detail: Format.line(a.album.artists.map(\.name).joined(separator: ", "), a.album.year, a.summaryText), text: a.description, picture: a.album.thumbnail.large,
                    link: a.playlistId.map { "https://www.youtube.com/playlist?list=\($0)" }
                )
            } else {
                let p = try await Self.playlist(id, kind, core)
                pager = TubePager(items: p.items, next: p.next)
                head = Head(
                    title: p.title, detail: Format.line(p.channel?.name, p.countText ?? p.count.map { t("{count} videos", ["count": Int($0)]) }), text: p.description, picture: p.thumbnail.large,
                    link: p.kind == .mix ? nil : "https://www.youtube.com/playlist?list=\(p.id.hasPrefix("VL") ? String(p.id.dropFirst(2)) : p.id)"
                )
            }
        } catch {
            if !Task.isCancelled { problem = Problem(error) }
        }
    }
}

/// A long text folded to a few lines; a tap opens it. Addresses and times in it can be tapped.
struct TubeMoreText: View {
    let text: String
    let lines: Int
    /// A time in the text was tapped, in seconds.
    var jump: ((Double) -> Void)?
    @State private var open = false
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(open ? Self.linked(text, times: jump != nil) : AttributedString(text)).type(.label).foregroundStyle(theme.text2).tint(theme.accent)
                .lineLimit(open ? nil : lines)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(open ? t("Show less") : t("Show more")).type(.label).fontWeight(.semibold).foregroundStyle(theme.accent)
                .frame(minHeight: 28)
                .onTapGesture { turn() }
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { turn() }
        }
        .contentShape(Rectangle())
        .onTapGesture { if !open { turn() } }
        .environment(\.openURL, OpenURLAction { url in
            if url.scheme == "prism-time", let secs = Double(url.host() ?? "") {
                jump?(secs)
                return .handled
            }
            if let target = tubeTarget(url: url.absoluteString), !isLookup(target) {
                Task { await TubeDesk.shared.open(url: url.absoluteString) }
                return .handled
            }
            // Over the video, not instead of it: "back" on the page leads here again.
            AppModel.shared.nav.openPage(url.absoluteString)
            return .handled
        })
    }

    private func isLookup(_ t: TubeTarget) -> Bool { if case .lookup = t { true } else { false } }
    private func turn() { withAnimation(Moves.quick(calm)) { open.toggle() } }

    /// Addresses and times like 1:02:03 become links.
    static func linked(_ text: String, times: Bool) -> AttributedString {
        var made = AttributedString(text)
        func link(_ range: NSRange, _ url: URL) {
            guard let r = Range(range, in: text) else { return }
            let from = made.index(made.startIndex, offsetByCharacters: text.distance(from: text.startIndex, to: r.lowerBound))
            made[from..<made.index(from, offsetByCharacters: text.distance(from: r.lowerBound, to: r.upperBound))].link = url
        }
        if let find = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) {
            for hit in find.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
                if let url = hit.url, ["http", "https"].contains(url.scheme ?? "") { link(hit.range, url) }
            }
        }
        if times {
            for (range, secs) in Self.times(in: text) { if let url = URL(string: "prism-time://\(secs)") { link(range, url) } }
        }
        return made
    }

    /// "1:02:03" and "4:05" with the second they mean.
    static func times(in text: String) -> [(NSRange, Int)] {
        guard let find = try? NSRegularExpression(pattern: #"(?<![\d:])(?:(\d{1,2}):)?([0-5]?\d):([0-5]\d)(?![\d:])"#) else { return [] }
        let all = text as NSString
        return find.matches(in: text, range: NSRange(location: 0, length: all.length)).map { m in
            let part = (1...3).map { n in m.range(at: n).location == NSNotFound ? 0 : Int(all.substring(with: m.range(at: n))) ?? 0 }
            return (m.range, part[0] * 3600 + part[1] * 60 + part[2])
        }
    }
}
