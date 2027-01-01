import PrismCore
import PrismShared
import SwiftUI

/// A song: its cover, big, over its own colours.
struct MusicPage<Bar: View>: View {
    let player: Player
    let leave: () -> Void
    let bar: () -> Bar
    @State private var options: PlayerOptions.Page?
    @State private var list = false
    @State private var pull: CGFloat = 0
    @GestureState private var down = false
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme
    @Environment(\.room) private var room

    init(player: Player, leave: @escaping () -> Void, @ViewBuilder bar: @escaping () -> Bar) {
        self.player = player
        self.leave = leave
        self.bar = bar
    }

    var body: some View {
        GeometryReader { g in
            let side = g.size.width > g.size.height
            VStack(spacing: 0) {
                Part(make: bar)
                if side {
                    HStack(spacing: 32) {
                        cover(max(60, min(g.size.width * 0.42, g.size.height - 90 - room.bar)))
                        VStack(spacing: 18) { words; controls(g.size.width * 0.44) }.frame(maxWidth: 480)
                    }
                    .padding(.horizontal, 28)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    Spacer(minLength: 8)
                    cover(min(g.size.width - 72, (g.size.height - room.bar) * 0.46, 460))
                    Spacer(minLength: 16)
                    VStack(spacing: 22) { words; controls(min(g.size.width, 520)) }.frame(maxWidth: 520).padding(.horizontal, 28)
                    Spacer(minLength: 16)
                }
            }
            // The app's bar stands under it.
            .padding(.bottom, room.bar)
        }
        .foregroundStyle(theme.text)
        .background { behind.underBars() }
        .offset(y: max(0, pull))
        // Light in the light theme: the clock above and the app's bar under it are the system's and
        // the app's, and stay as they are everywhere else.
        .environment(\.onPage, !theme.dark)
        .sheet(item: $options) { PlayerOptions(player: player, first: $0) }
        .sheet(isPresented: $list) { PlayerQueuePanel(player: player) }
        .onAppear { player.page(true) }
        .onDisappear { player.page(false) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("player")
    }

    /// The colours of the cover, far out of focus.
    private var behind: some View {
        ZStack {
            if theme.dark { Color(red: 0.05, green: 0.055, blue: 0.08) } else { Backdrop() }
            if let media = player.media, !theme.lightweight {
                Poster(media: media, fits: false).blur(radius: 70, opaque: true).opacity(theme.dark ? 0.55 : 0.28).scaleEffect(1.3)
            }
            if theme.dark { LinearGradient(colors: [.black.opacity(0.15), .black.opacity(0.6)], startPoint: .top, endPoint: .bottom) }
        }
        .clipped()
        .ignoresSafeArea()
    }

    private func cover(_ side: CGFloat) -> some View {
        let shape = RoundedRectangle(cornerRadius: 28, style: .continuous)
        return ZStack {
            shape.fill(LinearGradient(colors: [theme.type("type-audio").opacity(0.4), theme.type("type-audio").opacity(0.12)], startPoint: .topLeading, endPoint: .bottomTrailing))
            Icon("music-note", size: side * 0.3, grows: false).foregroundStyle(theme.type("type-audio"))
            if let media = player.media { Poster(media: media, fits: false) }
        }
        .frame(width: max(80, side), height: max(80, side))
        .clipShape(shape)
        .overlay(shape.strokeBorder((theme.dark ? Color.white : .black).opacity(theme.dark ? 0.14 : 0.06), lineWidth: 1))
        .shadow(color: .black.opacity(theme.lightweight ? 0 : theme.dark ? 0.45 : 0.18), radius: 30, y: 16)
        .scaleEffect(player.isOn || calm ? 1 : 0.94)
        .animation(Moves.change(calm), value: player.isOn)
        .contentShape(shape)
        .gesture(
            DragGesture(minimumDistance: 16)
                .updating($down) { _, down, _ in down = true }
                .onChanged { pull = $0.translation.height }
                .onEnded { v in
                    if v.translation.height > 110 || v.predictedEndTranslation.height > 320 { leave() } else if v.translation.width < -60 { player.next() } else if v.translation.width > 60, player.hasPrevious { player.go(to: player.place - 1) }
                    withAnimation(Moves.change(calm)) { pull = 0 }
                }
        )
        .settles(down) { if pull != 0 { withAnimation(Moves.change(calm)) { pull = 0 } } }
        .accessibilityHidden(true)
    }

    private var words: some View {
        VStack(spacing: 5) {
            if case .failed(let trouble) = player.state {
                TroubleView(player: player, trouble: trouble, small: true).frame(height: 150).clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
            } else {
                Text(player.media?.title ?? "").type(.title2).lineLimit(2).minimumScaleFactor(0.85)
                Text(player.media?.detail ?? " ").type(.label, digits: true).foregroundStyle(theme.text2).lineLimit(1)
            }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .contain)
    }

    private func controls(_ width: CGFloat) -> some View {
        VStack(spacing: 18) {
            TimeRow(player: player)
            PlayButtons(player: player, width: width)
            HStack(spacing: 0) {
                small(t("Playback speed: {speed}", ["speed": speedText(player.speed)]), text: speedText(player.speed), on: player.speed != 1) { options = .speed }
                small(player.shuffled ? t("Shuffle") : t("Shuffle"), icon: "shuffle", on: player.shuffled) { player.set(shuffled: !player.shuffled) }
                small(player.again == .one ? t("Repeat: this one") : player.again == .all ? t("Repeat: all") : t("Repeat: off"), icon: player.again == .one ? "repeat-one" : "repeat", on: player.again != .off) { player.turnAgain() }
                small(t("Sleep timer"), icon: "sleep", on: player.sleep != nil) { options = .sleep }
                small(t("Up next"), icon: "playlist") { list = true }
            }
        }
    }

    private func small(_ label: String, icon: String? = nil, text: String? = nil, on: Bool = false, _ run: @escaping () -> Void) -> some View {
        EdgeButton(label: label, icon: icon, text: text, on: on, action: run).frame(maxWidth: .infinity)
    }
}

/// What plays next; a tap plays it now.
struct PlayerQueuePanel: View {
    let player: Player

    var body: some View {
        Panel(t("Up next"), height: .half) {
            LazyVStack(spacing: 2) {
                ForEach(Array(player.queue.enumerated()), id: \.element.id) { n, m in
                    QueueRow(media: m, on: n == player.place) { player.go(to: n) }
                }
            }
        }
    }
}
