import PrismCore
import PrismShared
import SwiftUI

/// What is playing, small above the bottom bar, when no page with the player is on the screen.
/// Its place is in the shell: `if Player.shared.isMini { MiniPlayer() }`.
struct MiniPlayer: View {
    static let height: CGFloat = 62
    private let player = Player.shared
    @State private var drop: CGFloat = 0
    @GestureState private var down = false
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        if let media = player.media {
            HStack(spacing: 4) {
                Button { player.show() } label: {
                    HStack(spacing: 12) {
                        ZStack {
                            if player.hasPicture { Color.black } else { MusicTile() }
                            if player.hasPicture { SurfaceView(player: player, fills: true, small: true) }
                            if !player.hasPicture || !player.seen { Poster(media: media, fits: false) }
                        }
                        .frame(width: player.hasPicture ? 66 : 44, height: player.hasPicture ? 42 : 44)
                        .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                        VStack(alignment: .leading, spacing: 1) {
                            Text(media.title).type(.label).fontWeight(.semibold).lineLimit(1)
                            if case .failed(let trouble) = player.state {
                                Text(t(trouble.problem.text)).type(.tiny).foregroundStyle(theme.danger).lineLimit(1)
                            } else if let detail = media.detail {
                                Text(detail).type(.tiny).foregroundStyle(theme.text2).lineLimit(1)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(height: Self.height)
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle(scale: 0.99))
                .accessibilityElement()
                .accessibilityLabel(t("Now playing") + ": " + media.title)
                .accessibilityHint(t("Open the player"))
                .accessibilityAddTraits(.isButton)
                .accessibilityIdentifier("player.mini")
                IconButton(player.isOn ? "pause" : "play", player.isOn ? t("Pause") : t("Play"), kind: .bare) { player.toggle() }
                IconButton("close", t("Stop playing"), kind: .bare, size: 20) { player.close() }
            }
            .padding(.leading, 9)
            .padding(.trailing, 4)
            .frame(height: Self.height)
            .overlay(alignment: .bottom) { Course(clock: player.clock).padding(.horizontal, 20) }
            .surface(.card)
            .floats(radius: 20)
            .offset(y: max(0, drop))
            .gesture(
                DragGesture(minimumDistance: 12)
                    .updating($down) { _, down, _ in down = true }
                    .onChanged { drop = $0.translation.height }
                    .onEnded { v in
                        if v.translation.height > 40 { player.close() } else if v.translation.height < -20 { player.show() }
                        withAnimation(Moves.quick(calm)) { drop = 0 }
                    }
            )
            .settles(down) { if drop != 0 { withAnimation(Moves.quick(calm)) { drop = 0 } } }
            .frame(maxWidth: 480)
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity)
            .accessibilityElement(children: .contain)
        }
    }

    /// The thin line of how far it is; the only part that changes all the time.
    private struct Course: View {
        let clock: PlayerClock
        @Environment(\.theme) private var theme

        var body: some View {
            GeometryReader { g in
                Capsule().fill(theme.accent).frame(width: g.size.width * clock.fraction)
            }
            .frame(height: 2.5)
            .background(theme.track, in: Capsule())
            .accessibilityHidden(true)
        }
    }
}

/// In the place of a cover when a song has none.
struct MusicTile: View {
    @Environment(\.theme) private var theme

    var body: some View {
        let tint = theme.type("type-audio")
        ZStack {
            theme.raised
            LinearGradient(colors: [tint.opacity(0.4), tint.opacity(0.14)], startPoint: .topLeading, endPoint: .bottomTrailing)
            GeometryReader { g in
                Icon("music-note", size: max(16, g.size.width * 0.3), grows: false).foregroundStyle(tint).frame(width: g.size.width, height: g.size.height)
            }
        }
        .accessibilityHidden(true)
    }
}

extension Player {
    /// Something plays and no page shows it.
    var isMini: Bool {
        // What couldn't be played leaves nothing behind when its page is left.
        if case .failed = state { return false }
        return state != .empty && pages == 0 && media != nil
    }

    /// Opens the page of what is playing.
    func show() {
        guard let media else { return }
        if media.isFile {
            let nav = AppModel.shared.nav
            nav.uncover()
            nav.cover = .player(media.id)
        } else {
            expand(media)
        }
    }
}
