import PrismCore
import PrismShared
import SwiftUI

/// What is known about the video that plays. It follows the player to the next one.
@Observable
final class TubeWatch {
    private(set) var id = ""
    private(set) var page: TubeVideoPage?
    private(set) var problem: Problem?
    private(set) var related = TubePager()
    private(set) var first: TubeComments?
    private(set) var liked = false
    @ObservationIgnored private var loading: Task<Void, Never>?

    func show(_ new: String) {
        guard new != id else { return }
        id = new
        read()
    }

    func read() {
        loading?.cancel()
        page = nil
        problem = nil
        first = nil
        liked = false
        related = TubePager()
        let id = id
        loading = Task { [weak self] in
            do {
                let core = try await AppModel.shared.store.ready()
                async let mark = TubeDesk.shared.isLiked(id)
                let new = try await core.tubeVideo(id: id)
                guard let self, !Task.isCancelled, self.id == id else { return }
                page = new
                related = TubePager(items: new.related.filter { if case .channel = $0 { false } else { true } }, next: new.relatedNext)
                TubeDesk.shared.learned(new)
                goOn()
                liked = await mark
                if let token = new.comments {
                    let some = try? await core.tubeComments(token: token)
                    if self.id == id { first = some }
                }
            } catch {
                guard let self, !Task.isCancelled, self.id == id else { return }
                problem = Problem(error)
            }
        }
    }

    /// After the last one of the queue a related one follows: the player's button for the next has
    /// something to do, and with "Autoplay next" it begins by itself.
    private func goOn() {
        let player = Player.shared
        guard !player.hasNext, player.media?.music != true else { return }
        let known = Set(player.queue.map(\.id))
        for case .video(let v) in related.items where v.kind == .video && !known.contains(v.id) && (v.duration ?? 0) < 3 * 3600 {
            return TubeDesk.shared.append(tubeStoredVideo(video: v))
        }
    }

    func like(_ on: Bool, _ video: TubeStored) async {
        liked = on
        let app = AppModel.shared
        if await !app.actions.attempt({ try await app.store.ready().tubeSetLiked(video: video, liked: on) }) { liked = !on }
        await TubeDesk.shared.read()
    }
}

/// The page of a video: the player at the top, and under it who made it, what it is about, what
/// people say and what to see next. A song has its cover instead.
struct WatchPage: View {
    private let player = Player.shared
    private let desk = TubeDesk.shared
    @State private var watch = TubeWatch()
    @State private var form: VideoForm?
    @State private var adding = false
    @State private var talking = false
    @State private var queue = false
    @Environment(\.theme) private var theme
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions

    var body: some View {
        SwiftUI.Group {
            if player.media == nil {
                Backdrop().underBars()
            } else if player.hasPicture {
                ZStack {
                    Backdrop().underBars()
                    PlayerStage(player: player, leave: { nav.leave() }) { bar } below: { below }
                }
            } else {
                MusicPage(player: player, leave: { nav.leave() }) { bar }
            }
        }
        // The small player's cross ends it, and nothing is left to show.
        .onChange(of: player.media == nil) { _, none in if none { nav.leave() } }
        .onChange(of: player.media?.id, initial: true) { _, id in if let id, player.media?.music == false { watch.show(id) } }
        .sheet(item: $form) { TubeDownloadPanel(form: $0) }
        .sheet(isPresented: $adding) { if let video { TubeAddPanel(video: video) } }
        .sheet(isPresented: $talking) { if let token = watch.page?.comments { TubeCommentsPanel(token: token, first: watch.first) { player.seek(to: $0); talking = false } } }
        .sheet(isPresented: $queue) { PlayerQueuePanel(player: player) }
    }

    private var video: TubeStored? { watch.page?.stored }

    private var bar: some View {
        PageBar(title: t("Prism Tube"), back: { nav.leave() }) {
            RouteButton()
            if player.queue.count > 1 { IconButton("queue", t("Up next"), kind: .bare) { queue = true }.accessibilityIdentifier("watch.queue") }
        }
    }

    // ----- under the picture

    private var below: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(watch.page?.title ?? player.media?.title ?? "").type(.title2).fixedSize(horizontal: false, vertical: true)
                    if let page = watch.page {
                        Text(Format.line(page.viewsText, page.publishedText ?? page.publishedAt.map { Format.date($0) }, page.kind == .live ? t("Live") : nil)).type(.label, digits: true).foregroundStyle(theme.text2)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
                .padding(.top, 16)
                if let page = watch.page {
                    Part { facts(page) }
                } else if let problem = watch.problem {
                    ProblemState(problem: problem) { _ in watch.read() }
                } else {
                    TubeSkeleton(rows: 4)
                }
            }
            .padding(.horizontal, 20)
        }
        .barSpace()
        .clipped()
    }

    @ViewBuilder private func facts(_ page: TubeVideoPage) -> some View {
        if let channel = page.channel {
            HStack(spacing: 12) {
                Button { desk.go(.channel(id: channel.id, name: channel.name)) } label: {
                    HStack(spacing: 12) {
                        TubeAvatar(name: channel.name, picture: channel.avatar?.large, side: 44)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(channel.name).type(.strong).lineLimit(1)
                            if let text = channel.subscribersText { Text(text).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(1) }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle(scale: 0.99))
                .accessibilityIdentifier("watch.channel")
                TubeFollowButton(id: channel.id, name: channel.name, avatar: channel.avatar?.large, quiet: true)
            }
            .padding(.top, 16)
        }
        Part { buttons(page) }.padding(.top, 16)
        if !page.chapters.isEmpty { Part { chapters(page) } }
        if !page.description.isEmpty {
            Card { TubeMoreText(text: page.description, lines: 3) { player.seek(to: $0) } }.padding(.top, 20)
        }
        if page.comments != nil { Part { talk }.padding(.top, 12) }
        if !watch.related.items.isEmpty {
            SectionHeader(t("More videos"))
            TubeItems(pager: watch.related)
        }
    }

    private func buttons(_ page: TubeVideoPage) -> some View {
        Sideways {
            GlassGroup {
                HStack(spacing: 8) {
                    let can = (page.kind == .video || page.kind == .short) && page.playability == .playable
                    Staged(url: tubeAddress(videoId: page.id)) { stage in
                        if can || stage != .none { StageButton(stage: stage, small: true) { form = desk.offer(page.id, title: page.title) }.accessibilityIdentifier("tube.download") }
                    }
                    ActionButton(watch.liked ? t("Liked") : page.likesText.map { Format.line($0) } ?? t("Like"), icon: watch.liked ? "star-filled" : "star", kind: .secondary, small: true) {
                        await watch.like(!watch.liked, page.stored)
                    }
                    .accessibilityLabel(watch.liked ? t("Remove from Liked") : t("Add to Liked"))
                    ActionButton(t("To a playlist"), icon: "playlist", kind: .secondary, small: true) { adding = true }.accessibilityIdentifier("watch.save")
                    if let link = URL(string: tubeAddress(videoId: page.id)) {
                        ShareLink(item: link) {
                            HStack(spacing: 7) {
                                Icon("share-up", size: 18)
                                Text(t("Share")).type(.label).fontWeight(.semibold)
                            }
                            .padding(.horizontal, 16).frame(minHeight: Look.small).glassCapsule()
                        }
                        .buttonStyle(PressStyle(glass: true))
                    }
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 10)
        }
        .padding(.vertical, -10)
        .padding(.horizontal, -20)
    }

    private func chapters(_ page: TubeVideoPage) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeader(t("Chapters"))
            Sideways {
                HStack(alignment: .top, spacing: 12) {
                    ForEach(Array(page.chapters.enumerated()), id: \.offset) { _, c in
                        Button { player.seek(to: Double(c.start)) } label: {
                            VStack(alignment: .leading, spacing: 7) {
                                WebPicture(source: (c.thumbnail ?? page.thumbnail).large, side: 136).frame(width: 136, height: 77)
                                    .clipShape(RoundedRectangle(cornerRadius: 13, style: .continuous))
                                Text(c.title).type(.caption).fontWeight(.semibold).lineLimit(2).multilineTextAlignment(.leading)
                                Text(Format.clock(Double(c.start))).type(.tiny, digits: true).foregroundStyle(theme.accent)
                            }
                            .frame(width: 136, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(PressStyle(scale: 0.98))
                        .accessibilityElement()
                        .accessibilityLabel(Format.line(c.title, Format.clock(Double(c.start))))
                        .accessibilityAddTraits(.isButton)
                    }
                }
                .padding(.horizontal, 20)
            }
            .padding(.horizontal, -20)
        }
    }

    private var talk: some View {
        Button { talking = true } label: {
            Card {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 8) {
                        Text(t("Comments")).type(.strong)
                        if let count = watch.first?.count { Text(Format.number(Double(count), digits: 0)).type(.label, digits: true).foregroundStyle(theme.text2) }
                        Spacer(minLength: 0)
                        Chevron()
                    }
                    if let one = watch.first?.comments.first {
                        HStack(alignment: .top, spacing: 10) {
                            TubeAvatar(name: one.author, picture: one.authorAvatar?.small, side: 26)
                            Text(one.text).type(.label).foregroundStyle(theme.text2).lineLimit(2).multilineTextAlignment(.leading)
                        }
                    }
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityIdentifier("watch.comments")
    }
}

/// The offer with the rays of quality, the same as everywhere in Prism.
struct TubeDownloadPanel: View {
    let form: VideoForm
    @Environment(\.dismiss) private var dismiss
    @Environment(Actions.self) private var actions

    var body: some View {
        let f = AddForm.video(form)
        Panel(f.title, height: f.isLong ? .tall : .fit) { AddFormView(form: f) } footer: {
            AddFormFooter(form: f) { count in
                actions.added(count)
                dismiss.forSure()
            }
        }
    }
}

// ----- comments

struct TubeCommentsPanel: View {
    let token: String
    let first: TubeComments?
    let jump: (Double) -> Void
    @State private var list: [TubeComment] = []
    @State private var sorts: [TubeSortChoice] = []
    @State private var sort: String?
    @State private var next: String?
    @State private var problem: Problem?
    @State private var loading = false
    /// Another order was picked meanwhile: the answer for the old one doesn't count.
    @State private var turn = 0
    @Environment(\.theme) private var theme
    @Environment(PrismStore.self) private var store

    var body: some View {
        Panel(t("Comments"), height: .tall) {
            if sorts.count > 1 {
                HStack(spacing: 8) {
                    ForEach(sorts, id: \.token) { s in
                        Chip(s.label, on: sort.map { $0 == s.token } ?? s.selected) {
                            sort = s.token
                            Task { await read(s.token, fresh: true) }
                        }
                    }
                }
            }
            LazyVStack(alignment: .leading, spacing: 20) {
                ForEach(list, id: \.id) { c in
                    TubeCommentView(comment: c, jump: jump)
                        .task { if c.id == list.last?.id, let next { await read(next, fresh: false) } }
                }
            }
            if let problem {
                ProblemState(problem: problem) { _ in await read(next ?? sort ?? token, fresh: list.isEmpty) }
            } else if loading {
                ProgressView().frame(maxWidth: .infinity, minHeight: 60)
            } else if list.isEmpty {
                EmptyState(t("No comments"))
            }
        }
        .task {
            if let first { take(first, fresh: true) } else { await read(token, fresh: true) }
        }
    }

    private func take(_ page: TubeComments, fresh: Bool) {
        if fresh { list = [] }
        let known = Set(list.map(\.id))
        list += page.comments.prefix(TubePager.most).filter { !known.contains($0.id) }
        next = page.next
        if !page.sorts.isEmpty { sorts = page.sorts }
    }

    private func read(_ token: String, fresh: Bool) async {
        guard fresh || !loading else { return }
        turn += 1
        let mine = turn
        loading = true
        problem = nil
        if fresh { (list, next) = ([], nil) }
        do {
            let page = try await store.ready().tubeComments(token: token)
            guard mine == turn else { return }
            take(page, fresh: fresh)
        } catch {
            guard mine == turn else { return }
            problem = Problem(error)
        }
        loading = false
    }
}

private struct TubeCommentView: View {
    let comment: TubeComment
    var answer = false
    let jump: (Double) -> Void
    @State private var replies: [TubeComment] = []
    @State private var next: String?
    @State private var open = false
    @Environment(\.theme) private var theme
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            TubeAvatar(name: comment.author.trimmingCharacters(in: ["@"]), picture: comment.authorAvatar?.large, side: answer ? 28 : 36)
            VStack(alignment: .leading, spacing: 5) {
                if comment.pinned { Text(t("Pinned")).type(.tiny).foregroundStyle(theme.accent) }
                HStack(spacing: 6) {
                    Text(comment.author).type(.caption).fontWeight(.semibold).lineLimit(1)
                        .foregroundStyle(comment.byOwner ? theme.accent : theme.text)
                    if let when = comment.publishedText { Text(when).type(.caption).foregroundStyle(theme.text3).lineLimit(1) }
                }
                if comment.text.count > 420 {
                    TubeMoreText(text: comment.text, lines: 6, jump: jump)
                } else {
                    Text(comment.text).type(.label).fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 14) {
                    if let likes = comment.likesText, !likes.isEmpty {
                        HStack(spacing: 5) {
                            Icon("star", size: 14)
                            Text(likes).type(.tiny, digits: true)
                        }
                        .foregroundStyle(theme.text3)
                        .accessibilityElement()
                        .accessibilityLabel(t("Likes: {count}", ["count": likes]))
                    }
                    if comment.replyCount > 0, comment.replies != nil {
                        ActionButton(open ? t("Hide replies") : t("{count} replies", ["count": Int(comment.replyCount)]), kind: .ghost, small: true) { await turn() }.padding(.leading, -8)
                    }
                }
                if open {
                    VStack(alignment: .leading, spacing: 16) {
                        ForEach(replies, id: \.id) { TubeCommentView(comment: $0, answer: true, jump: jump) }
                        if next != nil { ActionButton(t("Show more"), kind: .ghost, small: true) { await more() } }
                    }
                    .padding(.top, 6)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func turn() async {
        if !open, replies.isEmpty {
            next = comment.replies
            await more()
        }
        open = !open && !replies.isEmpty
    }

    private func more() async {
        guard let token = next else { return }
        await actions.attempt {
            let page = try await store.ready().tubeComments(token: token)
            let known = Set(replies.map(\.id))
            replies += page.comments.filter { !known.contains($0.id) }
            next = page.next
        }
    }
}
