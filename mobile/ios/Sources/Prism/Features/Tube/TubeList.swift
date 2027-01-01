import Foundation
import Observation
import PrismCore
import PrismShared
import SwiftUI

extension TubeItem {
    /// The same row in every list. A song and a video can have the same ID at YouTube.
    nonisolated var key: String {
        switch self {
        case .video(let v): "v." + v.id
        case .song(let s): "s." + s.id
        case .channel(let c): "c." + c.id
        case .artist(let a): "r." + a.id
        case .playlist(let p): "p." + p.id
        case .album(let a): "a." + a.id
        }
    }

    var stored: TubeStored? {
        switch self {
        case .video(let v): v.kind == .upcoming ? nil : tubeStoredVideo(video: v)
        case .song(let s): tubeStoredSong(song: s)
        default: nil
        }
    }
}

/// A list without an end. YouTube repeats rows on further pages and sometimes sends a page with
/// nothing new: those are left out, and the next one is asked, a few times at most.
@Observable
final class TubePager {
    private(set) var items: [TubeItem] = []
    private(set) var next: String?
    private(set) var loading = false
    private(set) var problem: Problem?
    @ObservationIgnored private var known: Set<String> = []
    @ObservationIgnored private var turn = 0
    @ObservationIgnored private let read: (String) async throws -> TubeList

    // isim measures every row many times over, so long lists take it minutes.
    #if ISIM
    static let most = 4
    #else
    static let most = Int.max
    #endif

    init(items: [TubeItem] = [], next: String? = nil, read: @escaping (String) async throws -> TubeList = { try await AppModel.shared.store.ready().tubeMore(next: $0) }) {
        self.read = read
        start(items, next)
    }

    func start(_ new: [TubeItem], _ token: String?) {
        turn += 1
        known = []
        items = []
        loading = false
        problem = nil
        next = token
        add(new)
    }

    @discardableResult
    private func add(_ new: [TubeItem]) -> Int {
        let fresh = new.prefix(Self.most).filter { known.insert($0.key).inserted }
        items += fresh
        return fresh.count
    }

    /// The last rows are near: gets more. Does nothing while something is on its way.
    func more() async {
        guard !loading, next != nil else { return }
        loading = true
        problem = nil
        let mine = turn
        do {
            var new = 0
            for _ in 0..<3 where new == 0 {
                guard let token = next else { break }
                let page = try await read(token)
                guard mine == turn else { return }
                next = page.next == token ? nil : page.next
                new = add(page.items)
            }
            // Only repeated rows: this is its end, or the wheel would turn for ever.
            if new == 0 { next = nil }
        } catch {
            guard mine == turn else { return }
            problem = Problem(error)
        }
        if mine == turn { loading = false }
    }
}

/// Rows or cards of a list, with more of them at its end.
struct TubeItems: View {
    let pager: TubePager
    /// Rows with small pictures; otherwise big pictures.
    var rows = true
    /// Nothing about the channel: they are all from one.
    var own = false
    /// A tap plays the whole list from here.
    var asQueue = false
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme

    var body: some View {
        LazyVGrid(columns: columns, alignment: .leading, spacing: rows ? 4 : 22) {
            ForEach(pager.items, id: \.key) { item in
                TubeItemView(item: item, rows: rows, own: own, all: pager.items, asQueue: asQueue)
                    .task { if item.key == pager.items.last?.key { await pager.more() } }
            }
        }
        if let problem = pager.problem {
            ProblemState(problem: problem) { _ in await pager.more() }
        } else if pager.next != nil {
            ProgressView().frame(maxWidth: .infinity, minHeight: 72).accessibilityLabel(t("Loading…"))
                // The last row asks for more when it comes near. Without any row nobody else would.
                .task(id: pager.items.isEmpty) { if pager.items.isEmpty { await pager.more() } }
        }
    }

    private var columns: [GridItem] {
        let least: CGFloat = rows ? 380 : 270
        return room.kind == .narrow && !room.low ? [GridItem(.flexible())] : [GridItem(.adaptive(minimum: least), spacing: rows ? 24 : 18, alignment: .top)]
    }
}

/// Any thing YouTube lists.
struct TubeItemView: View {
    let item: TubeItem
    var rows = true
    var own = false
    var all: [TubeItem] = []
    var asQueue = false

    var body: some View {
        switch item {
        case .video(let v):
            if rows { TubeVideoRow(video: v, own: own, open: open) } else { TubeVideoCard(video: v, own: own, open: open) }
        case .song(let s): TubeSongRow(song: s, open: open)
        case .channel(let c): TubeChannelRow(id: c.id, name: c.name, detail: Format.line(c.subscribersText, c.handle), avatar: c.avatar?.large, verified: c.verified, open: open)
        case .artist(let a): TubeChannelRow(id: a.id, name: a.name, detail: a.audienceText ?? t("Artist"), avatar: a.thumbnail.large, verified: false, follows: false, open: open)
        case .playlist(let p): TubePlaylistRow(title: p.title, detail: Format.line(p.channel?.name, p.countText ?? p.count.map { t("{count} videos", ["count": $0]) }), picture: p.thumbnail.large, mix: p.kind == .mix, open: open)
        case .album(let a): TubePlaylistRow(title: a.title, detail: Format.line(a.artists.map(\.name).joined(separator: ", "), a.year), picture: a.thumbnail.large, square: true, open: open)
        }
    }

    private func open() {
        if asQueue, let me = item.stored { TubeDesk.shared.play(me, queue: all.compactMap(\.stored)) } else { TubeDesk.shared.open(item, among: all) }
    }
}
