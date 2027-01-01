import PrismCore
import PrismShared
import SwiftUI

/// A picture from the web that fills the room it is given.
struct WebPicture: View {
    let source: String?
    /// A sharper one of the same thing, which not every video has.
    var better: String?
    /// The longer side in points.
    var side: CGFloat = 360
    var icon = "video"
    var tint = "type-video"
    @State private var image: UIImage?
    @Environment(\.displayScale) private var scale
    @Environment(\.theme) private var theme

    var body: some View {
        GeometryReader { g in
            if let image = image ?? known {
                let ratio = image.size.width / max(1, image.size.height)
                let high = max(g.size.height, g.size.width / max(0.1, ratio))
                Image(uiImage: image).resizable().frame(width: high * ratio, height: high)
                    .frame(width: g.size.width, height: g.size.height).clipped().transition(.opacity)
            } else {
                Icon(icon, size: min(34, side * 0.4), grows: false).foregroundStyle(theme.type(tint).opacity(0.55)).frame(width: g.size.width, height: g.size.height).background(theme.well)
            }
        }
            .accessibilityHidden(true)
            .task(id: source) {
                image = nil
                guard let source, known == nil else { return }
                var made: UIImage?
                if let better { made = await Pictures.shared.load(better, side: side * scale) }
                if made == nil { made = await Pictures.shared.load(source, side: side * scale) }
                if !Task.isCancelled { withAnimation(.easeOut(duration: 0.18)) { image = made } }
            }
    }

    private var known: UIImage? { [better, source].compactMap { $0 }.lazy.compactMap { Pictures.shared.known($0, side: side * scale) }.first }
}

/// Things beside each other that scroll. The room a page leaves for its bars is for the page, not
/// for the scroll views in it.
struct Sideways<Content: View>: View {
    @ViewBuilder let content: Content
    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) { content }
            .contentMargins(.vertical, 0, for: .scrollContent)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct TubeChips<Content: View>: View {
    @ViewBuilder let content: Content
    @Environment(\.room) private var room
    var body: some View { ChipRow(inset: room.margin) { content }.contentMargins(.vertical, 0, for: .scrollContent).fixedSize(horizontal: false, vertical: true) }
}

/// The picture of a video with what is known about it: its length, live, how far it was watched,
/// and that it is in the phone.
struct TubeThumb: View {
    let id: String
    let picture: String
    var duration: UInt32?
    var kind = TubeKind.video
    var side: CGFloat = 360
    var radius: CGFloat = 14
    @Environment(\.theme) private var theme
    private let desk = TubeDesk.shared

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let mark = desk.marks[id]
        let small = side < 220
        WebPicture(source: picture, better: side > 300 ? "https://i.ytimg.com/vi/\(id)/hq720.jpg" : nil, side: side)
            .aspectRatio(16 / 9, contentMode: .fit)
            .overlay {
                if mark?.watched == true { Color.black.opacity(0.32) }
            }
            .overlay(alignment: .bottomTrailing) { plate(small).padding(small ? 5 : 8).padding(.bottom, seen(mark) == nil ? 0 : 3) }
            .overlay(alignment: .topLeading) {
                if desk.file(of: id) != nil {
                    Icon("download", size: small ? 13 : 16, grows: false).foregroundStyle(.white)
                        .frame(width: small ? 22 : 28, height: small ? 22 : 28)
                        .background(theme.solid, in: Circle())
                        .padding(small ? 5 : 8)
                }
            }
            .overlay(alignment: .bottom) {
                if let seen = seen(mark) {
                    GeometryReader { g in
                        ZStack(alignment: .leading) {
                            Rectangle().fill(.white.opacity(0.35))
                            Rectangle().fill(theme.solid).frame(width: g.size.width * seen)
                        }
                    }
                    .frame(height: small ? 3 : 4)
                }
            }
            .clipShape(shape)
            .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
            .accessibilityHidden(true)
            .onAppear { desk.want(id) }
    }

    private func seen(_ mark: TubeMark?) -> Double? {
        guard let mark, mark.watched || mark.position > 0 else { return nil }
        if mark.watched { return 1 }
        guard let all = mark.duration ?? duration, all > 0 else { return nil }
        return min(1, Double(mark.position) / Double(all))
    }

    @ViewBuilder private func plate(_ small: Bool) -> some View {
        let text: String? = switch kind {
        case .live: t("Live")
        case .upcoming: t("Soon")
        case .short where duration == nil: t("Shorts")
        default: duration.map { Format.clock(Double($0)) }
        }
        if let text {
            Text(text).type(.tiny, digits: true).fontWeight(.semibold).foregroundStyle(.white)
                .padding(.horizontal, small ? 5 : 7).padding(.vertical, small ? 2 : 3)
                .background(kind == .live ? Color(red: 0.86, green: 0.13, blue: 0.2) : .black.opacity(0.74), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
        }
    }
}

/// The round picture of a channel, or its first letter.
struct TubeAvatar: View {
    let name: String
    let picture: String?
    var side: CGFloat = 40
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack {
            Circle().fill(LinearGradient(colors: [theme.accent.opacity(0.42), theme.accent.opacity(0.18)], startPoint: .topLeading, endPoint: .bottomTrailing))
            Text(name.prefix(1).uppercased()).font(.system(size: side * 0.42, weight: .semibold, design: .rounded)).foregroundStyle(theme.accent)
            if let picture { AvatarPicture(source: picture, side: side) }
        }
        .frame(width: side, height: side)
        .clipShape(Circle())
        .overlay(Circle().strokeBorder(theme.border, lineWidth: 1))
        .accessibilityHidden(true)
    }

    private struct AvatarPicture: View {
        let source: String
        let side: CGFloat
        @State private var image: UIImage?
        @Environment(\.displayScale) private var scale

        var body: some View {
            SwiftUI.Group {
                if let image = image ?? Pictures.shared.known(source, side: side * scale) { Image(uiImage: image).resizable().scaledToFill() } else { Color.clear }
            }
            .task(id: source) { image = await Pictures.shared.load(source, side: side * scale) }
        }
    }
}

extension TubeVideo {
    /// "1,2 mil. zhlédnutí · před 3 dny"
    var facts: String {
        if kind == .upcoming { return startsAt.map { t("Begins {time}", ["time": Format.date($0)]) } ?? t("Soon") }
        return Format.line(viewsText, publishedText ?? publishedAt.map { Format.date($0) })
    }
}

/// The big one: the picture as wide as the page.
struct TubeVideoCard: View {
    let video: TubeVideo
    var own = false
    let open: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            Button(action: open) { TubeThumb(id: video.id, picture: video.thumbnail.large, duration: video.duration, kind: video.kind, side: 420, radius: Look.card) }
                .buttonStyle(PressStyle(scale: 0.985))
                .accessibilityHidden(true)
            HStack(alignment: .top, spacing: 12) {
                if !own, let channel = video.channel {
                    Button { if let id = channel.id { TubeDesk.shared.open(.channel(id: id, name: channel.name)) } } label: { TubeAvatar(name: channel.name, picture: channel.avatar?.small ?? followed(channel)) }
                        .buttonStyle(PressStyle())
                        .accessibilityLabel(t("Channel {name}", ["name": channel.name]))
                }
                Button(action: open) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(video.title).type(.strong).lineLimit(2)
                        Text(Format.line(own ? nil : video.channel?.name, video.facts)).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(2)
                    }
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle(scale: 0.99))
                .accessibilityElement()
                .accessibilityLabel(Format.line(video.title, video.channel?.name, video.facts))
                .accessibilityAddTraits(.isButton)
                .accessibilityIdentifier("tube.video")
                TubeVideoMenu(video: tubeStoredVideo(video: video), live: video.kind == .live || video.kind == .upcoming).padding(.top, -8).padding(.trailing, -10)
            }
        }
    }

    private func followed(_ channel: TubeAuthor) -> String? { TubeDesk.shared.subscriptions.first { $0.channelId == channel.id }?.avatar }
}

/// A video in a list.
struct TubeVideoRow: View {
    let video: TubeVideo
    var own = false
    let open: () -> Void

    var body: some View {
        TubeStoredRow(
            video: tubeStoredVideo(video: video), picture: video.thumbnail.large, kind: video.kind, detail: Format.line(own ? nil : video.channel?.name, video.facts), open: open
        )
    }
}

/// A video Prism keeps in the history or a playlist looks the same as one from YouTube.
struct TubeStoredRow: View {
    let video: TubeStored
    var picture: String?
    var kind = TubeKind.video
    var detail: String?
    /// More lines for its menu: "Remove from the playlist".
    var remove: (title: String, run: () -> Void)?
    let open: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        HStack(alignment: .top, spacing: 4) {
            Button(action: open) {
                let stack = size.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(alignment: .top, spacing: 13))
                stack {
                    TubeThumb(id: video.id, picture: picture ?? video.thumbnail, duration: video.duration, kind: kind, side: 146).frame(width: 146)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(video.title).type(.label).fontWeight(.semibold).lineLimit(size.isAccessibilitySize ? 4 : 2)
                        Text(detail ?? video.channelName ?? "").type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(2)
                    }
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 1)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityElement()
            .accessibilityLabel(Format.line(video.title, detail ?? video.channelName, video.duration.map { Format.clock(Double($0)) }))
            .accessibilityAddTraits(.isButton)
            .accessibilityIdentifier("tube.video")
            TubeVideoMenu(video: video, live: kind == .live || kind == .upcoming, remove: remove).padding(.top, -8).padding(.trailing, -10)
        }
        .padding(.vertical, 7)
    }
}

struct TubeSongRow: View {
    let song: TubeSong
    let open: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 4) {
            Button(action: open) {
                HStack(spacing: 13) {
                    WebPicture(source: song.thumbnail.large, side: 52, icon: "music-note", tint: "type-audio")
                        .frame(width: 52, height: 52)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    VStack(alignment: .leading, spacing: 3) {
                        Text(song.title).type(.label).fontWeight(.semibold).lineLimit(1).foregroundStyle(Player.shared.media?.id == song.id ? theme.accent : theme.text)
                        Text(Format.line(song.artists.map(\.name).joined(separator: ", "), song.duration.map { Format.clock(Double($0)) })).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(1)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityElement()
            .accessibilityLabel(Format.line(song.title, song.artists.map(\.name).joined(separator: ", ")))
            .accessibilityAddTraits(.isButton)
            .accessibilityIdentifier("tube.song")
            TubeVideoMenu(video: tubeStoredSong(song: song), live: false).padding(.trailing, -10)
        }
        .padding(.vertical, 6)
    }
}

struct TubeChannelRow: View {
    let id: String
    let name: String
    var detail: String?
    let avatar: String?
    var verified = false
    var follows = true
    let open: () -> Void

    var body: some View {
        ListRow(name, detail: detail, action: open) {
            TubeAvatar(name: name, picture: avatar, side: 52)
        } trailing: {
            if follows { TubeFollowButton(id: id, name: name, avatar: avatar) }
        }
    }
}

struct TubePlaylistRow: View {
    let title: String
    let detail: String
    let picture: String?
    var square = false
    var mix = false
    var icon = "playlist"
    let open: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: open) {
            HStack(spacing: 13) {
                TubeStack(picture: picture, width: square ? 72 : 146, square: square, icon: mix ? "shuffle" : icon)
                VStack(alignment: .leading, spacing: 4) {
                    Text(title).type(.label).fontWeight(.semibold).lineLimit(2)
                    Text(detail).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(2)
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                Chevron()
            }
            .padding(.vertical, 7)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement()
        .accessibilityLabel(Format.line(title, detail))
        .accessibilityAddTraits(.isButton)
    }
}

/// Several videos: a picture with the edges of others behind it.
struct TubeStack: View {
    let picture: String?
    let width: CGFloat
    var square = false
    var icon = "playlist"
    @Environment(\.theme) private var theme

    var body: some View {
        let high = square ? width : width * 9 / 16
        let radius = min(18, width * 0.1 + 2)
        VStack(spacing: 2) {
            ForEach(0..<2, id: \.self) { n in
                UnevenRoundedRectangle(topLeadingRadius: 6, topTrailingRadius: 6, style: .continuous)
                    .fill(theme.accent.opacity(n == 0 ? 0.28 : 0.5))
                    .frame(width: width * (n == 0 ? 0.78 : 0.89), height: 3)
            }
            WebPicture(source: picture, side: width, icon: icon)
                .frame(width: width, height: high)
                .overlay(alignment: .bottomTrailing) {
                    if picture != nil {
                        Icon(icon, size: 14, grows: false).foregroundStyle(.white).padding(5).background(.black.opacity(0.66), in: RoundedRectangle(cornerRadius: 8, style: .continuous)).padding(5)
                    }
                }
                .clipShape(RoundedRectangle(cornerRadius: radius, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: radius, style: .continuous).strokeBorder(theme.border, lineWidth: 1))
        }
        .accessibilityHidden(true)
    }
}

/// Subscribed or not. The state changes under the finger; the core follows.
struct TubeFollowButton: View {
    let id: String
    let name: String
    let avatar: String?
    /// Another button of the page is the main one.
    var quiet = false
    @State private var turned: Bool?
    private let desk = TubeDesk.shared

    var body: some View {
        let on = turned ?? desk.isFollowed(id)
        ActionButton(on ? t("Subscribed") : t("Subscribe"), icon: on ? "check" : "plus", kind: on || quiet ? .secondary : .primary, small: true) {
            turned = !on
            Haptics.shared.play(.added)
            await desk.follow(id, name, avatar, on: !on)
            turned = nil
        }
        .accessibilityLabel(on ? t("Unsubscribe from {name}", ["name": name]) : t("Subscribe to {name}", ["name": name]))
        .accessibilityIdentifier("tube.follow")
    }
}

/// Everything that can be done with a video, behind the three dots of its row.
struct TubeVideoMenu: View {
    let video: TubeStored
    /// Live streams can be watched, not downloaded.
    let live: Bool
    var remove: (title: String, run: () -> Void)?
    @State private var adding = false
    /// The offer to download over the page of a video; elsewhere the app shows its own.
    @State private var form: VideoForm?
    private let desk = TubeDesk.shared
    @Environment(Navigation.self) private var nav
    @Environment(PrismStore.self) private var store
    @Environment(Notices.self) private var notices

    var body: some View {
        Menu {
            if let file = desk.file(of: video.id) {
                MenuItem(t("Play the downloaded file"), icon: "play") { nav.cover = .player(file) }
            } else if !live {
                MenuItem(t("Download"), icon: "download") { download() }
            }
            if let now = Player.shared.media, now.id != video.id {
                MenuItem(t("Play after this one"), icon: "queue") {
                    desk.next(video)
                    notices.say(t("Added to the queue"), icon: "queue")
                }
            }
            MenuItem(t("Watch later"), icon: "clock") { Task { await desk.keepForLater(video) } }
            MenuItem(t("Add to a playlist"), icon: "playlist") { adding = true }
            if let link = URL(string: tubeAddress(videoId: video.id)) {
                ShareLink(item: link) { Label { Text(t("Share")) } icon: { Image(glyph: "share-up") } }
            }
            if let id = video.channelId, let name = video.channelName, !video.music {
                MenuItem(t("Go to the channel"), icon: "user") { desk.open(.channel(id: id, name: name)) }
            }
            if let remove {
                Divider()
                MenuItem(remove.title, icon: "trash", role: .destructive, action: remove.run)
            }
        } label: {
            IconPlate(icon: "more", kind: .bare, size: 20)
        }
        .accessibilityLabel(t("Options: {name}", ["name": video.title]))
        .accessibilityIdentifier("tube.more")
        .sheet(isPresented: $adding) { TubeAddPanel(video: video) }
        .sheet(item: $form) { TubeDownloadPanel(form: $0) }
    }

    private func download() {
        if case .player? = nav.cover { form = desk.offer(video.id, title: video.title) } else { desk.download(video.id, title: video.title) }
    }
}
