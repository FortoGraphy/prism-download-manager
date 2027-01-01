import AVFoundation
import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The picture of the player with everything over it: captions, buttons, gestures, errors. What
/// plays is shown wherever this view is; the size is up to the page around it.
struct PlayerView: View {
    let player: Player
    /// It fills the window: buttons keep clear of the notch and the home indicator.
    var full = false
    /// What the notch and the home indicator cover of it.
    var safe = EdgeInsets()
    /// The button for the full screen; nil when the page has none.
    var toggleFull: (() -> Void)?
    /// The picture was pulled down.
    var pulled: (() -> Void)?

    /// What a gesture is doing, said in the middle of the picture.
    private enum Hint: Equatable {
        case jump(PlayerTouches.Side, Int)
        case light(Double)
        case volume(Double)
    }

    @State private var shown = true
    /// Whether the buttons were there before the first tap of a double one.
    @State private var before = true
    @State private var uses = 0
    @State private var sliding = false
    @State private var hint: Hint?
    @State private var hints = 0
    @State private var fills = false
    @State private var pull: CGFloat = 0
    @State private var side = PlayerTouches.Side.middle
    @State private var light = 0.5
    @State private var sound = 0.5
    @State private var knob = SystemVolume.Knob()
    @State private var options: PlayerOptions.Page?
    @State private var reader = UIAccessibility.isVoiceOverRunning
    @AppStorage("captionSize") private var captionSize = 1.0
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme

    var body: some View {
        // Read here, not only in the closure: that alone wouldn't draw this view again.
        let _ = (player.seen, player.media?.id)
        GeometryReader { g in
            ZStack {
                Color.black
                picture(g.size)
                CaptionLine(player: player, size: captionSize, low: controls, full: full, height: g.size.height)
                    .padding(.bottom, full ? max(safe.bottom, 12) : 0)
                touches
                if let trouble = failed {
                    TroubleView(player: player, trouble: trouble, small: g.size.height < 300)
                } else if player.locked {
                    LockedLayer(player: player).padding(safe)
                } else {
                    Part { buttons(g.size, safe) }
                }
                hintView
                if let part = player.skipped, !player.locked { skippedBar(part).padding(safe) }
            }
            .frame(width: g.size.width, height: g.size.height)
            .clipped()
        }
        .environment(\.colorScheme, .dark)
        .task(id: "\(uses) \(player.state == .playing) \(sliding) \(options == nil) \(reader)") { await hideLater() }
        .onReceive(NotificationCenter.default.publisher(for: UIAccessibility.voiceOverStatusDidChangeNotification)) { _ in reader = UIAccessibility.isVoiceOverRunning }
        .sheet(item: $options) { PlayerOptions(player: player, first: $0) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("player")
    }

    private var failed: PlayerTrouble? { if case .failed(let t) = player.state { t } else { nil } }
    /// The buttons are to be seen.
    private var controls: Bool { shown && !player.locked && failed == nil }

    // ----- the picture

    @ViewBuilder private func picture(_ size: CGSize) -> some View {
        if player.hasPicture {
            SurfaceView(player: player, fills: fills && full)
            if !player.seen, let media = player.media { Poster(media: media) }
        } else if let media = player.media {
            Poster(media: media)
        }
    }

    private var touches: some View {
        PlayerTouches(
            tap: {
                guard !player.locked else { return use() }
                before = shown
                show(!shown)
            },
            again: { side, count in
                guard !player.locked, player.canSeek else { return }
                let ahead = side == .right
                player.skip(ahead ? player.step : -player.step)
                show(before)
                say(.jump(side, Int(player.step) * count))
            },
            hold: { on in
                guard !player.locked else { return }
                if on { if player.hold(true) { Haptics.shared.play(.hold); show(false) } } else { player.hold(false) }
            },
            drag: { if !player.locked { drag($0) } },
            fill: { apart in
                guard full else { if apart { toggleFull?() }; return }
                withAnimation(Moves.change(calm)) { fills = apart }
            }
        )
        .accessibilityHidden(true)
        .background { SystemVolume(knob: knob).frame(width: 1, height: 1).opacity(0.02).allowsHitTesting(false) }
    }

    private var swipes: Bool { player.store.settings?.mobile.player.swipe ?? true }

    private func drag(_ d: PlayerTouches.Drag) {
        switch d {
        case .began(let at):
            pull = 0
            // The sides belong to brightness and volume only in the full screen; a small picture
            // is pulled down anywhere.
            side = full && swipes ? at : .middle
            light = Double(UIScreen.main.brightness)
            sound = Double(knob.value)
        case .moved(let up):
            pull += up
            switch side {
            case .left:
                light = min(1, max(0, light + up / 220))
                UIScreen.main.brightness = light
                say(.light(light))
            case .right where knob.works:
                sound = min(1, max(0, sound + up / 220))
                knob.set(Float(sound))
                say(.volume(sound))
            default: break
            }
        case .ended(let speed):
            guard side == .middle || side == .right && !knob.works else { return }
            if pull < -70 || speed < -900 && pull < -20 {
                if full, let toggleFull { toggleFull() } else { pulled?() }
            } else if !full, pull > 60 {
                toggleFull?()
            }
        }
    }

    // ----- the buttons

    private func show(_ on: Bool) {
        withAnimation(.easeOut(duration: calm ? 0.1 : 0.18)) { shown = on || reader }
        use()
    }

    private func use() { uses += 1 }

    private func hideLater() async {
        guard player.state == .playing, !sliding, options == nil, !reader else {
            if player.state != .playing, !shown, player.state != .waiting { withAnimation(.easeOut(duration: 0.18)) { shown = true } }
            return
        }
        try? await Task.sleep(for: .seconds(3.2))
        if !Task.isCancelled { withAnimation(.easeOut(duration: calm ? 0.1 : 0.25)) { shown = false } }
    }

    private func buttons(_ size: CGSize, _ safe: EdgeInsets) -> some View {
        ZStack {
            LinearGradient(
                stops: [.init(color: .black.opacity(0.5), location: 0), .init(color: .clear, location: 0.34), .init(color: .clear, location: 0.52), .init(color: .black.opacity(0.72), location: 1)],
                startPoint: .top, endPoint: .bottom
            )
            .allowsHitTesting(false)
            VStack(spacing: 0) {
                HStack(alignment: .top, spacing: 8) {
                    if full, let media = player.media {
                        if let toggleFull { EdgeButton(label: t("Leave the full screen"), icon: "chevron-down", action: toggleFull) }
                        VStack(alignment: .leading, spacing: 1) {
                            Text(media.title).type(.strong).lineLimit(1)
                            if let detail = media.detail { Text(detail).type(.caption).opacity(0.8).lineLimit(1) }
                        }
                        .foregroundStyle(.white)
                        .shadow(color: .black.opacity(0.5), radius: 3)
                        .frame(minHeight: 44)
                        .accessibilityElement(children: .combine)
                    }
                    Spacer(minLength: 0)
                    TopButtons(player: player, open: { options = $0 }, used: use)
                }
                .padding(.horizontal, full ? 10 : 6)
                .padding(.top, 4)
                Spacer(minLength: 0)
                TimeRow(player: player, full: player.hasPicture ? toggleFull : nil) { on in
                    sliding = on
                    use()
                }
                .padding(.leading, full ? 20 : 12)
                .padding(.trailing, full ? 12 : 6)
                .padding(.bottom, full ? 8 : 0)
            }
            PlayButtons(player: player, width: size.width, used: use)
        }
        .padding(safe)
        .opacity(shown ? 1 : 0)
        .allowsHitTesting(shown)
        .accessibilityHidden(!shown)
    }

    // ----- hints

    private func say(_ h: Hint) {
        hint = h
        hints += 1
        let mine = hints
        Task {
            try? await Task.sleep(for: .milliseconds(700))
            if hints == mine { withAnimation(.easeOut(duration: 0.15)) { hint = nil } }
        }
    }

    @ViewBuilder private var hintView: some View {
        if player.held {
            pill(icon: "track-next", text: speedText(player.store.settings?.mobile.player.holdSpeed ?? 2)).frame(maxHeight: .infinity, alignment: .top).padding(.top, 14)
        }
        switch hint {
        case .jump(let side, let secs):
            pill(icon: side == .right ? "skip-forward" : "skip-back", text: t("{count} s", ["count": secs]))
                .frame(maxWidth: .infinity, alignment: side == .right ? .trailing : .leading).padding(.horizontal, 36)
        case .light(let v): level("sun", v)
        case .volume(let v): level(v <= 0 ? "sound-off" : "sound", v)
        case nil: EmptyView()
        }
    }

    private func level(_ icon: String, _ value: Double) -> some View {
        HStack(spacing: 10) {
            Icon(icon, size: 20, grows: false)
            ZStack(alignment: .leading) {
                Capsule().fill(.white.opacity(0.3))
                Capsule().fill(.white).frame(width: 110 * value)
            }
            .frame(width: 110, height: 5)
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 16).frame(height: 44)
        .glassCapsule(.dark)
        .frame(maxHeight: .infinity, alignment: .top).padding(.top, 14)
        .allowsHitTesting(false)
    }

    private func pill(icon: String, text: String) -> some View {
        HStack(spacing: 8) {
            Icon(icon, size: 20, grows: false)
            Text(text).font(.system(size: 15, weight: .semibold)).monospacedDigit()
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 16).frame(height: 40)
        .glassCapsule(.dark)
        .allowsHitTesting(false)
        .transition(.opacity)
    }

    private func skippedBar(_ part: PlayerMedia.Skip) -> some View {
        HStack(spacing: 4) {
            Text(part.title).type(.label).lineLimit(1).padding(.leading, 14)
            Button { player.unskip() } label: {
                Text(t("Undo")).type(.label).fontWeight(.semibold).padding(.horizontal, 12).frame(minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(PressStyle())
        }
        .foregroundStyle(.white)
        .glassCapsule(.dark)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
        .padding(.trailing, 12).padding(.bottom, shown ? 52 : 12)
        .transition(.opacity)
    }
}

extension PlayerOptions.Page: Identifiable {
    var id: Self { self }
}

extension Theme {
    /// Over a film, a cover or a photo everything is dark, with the user's own accent.
    var night: Theme {
        guard !dark else { return self }
        var t = self
        t.dark = true
        t.palette = .dark
        t.accents = accentsOnDark
        return t
    }
}

/// The picture before the video starts, and the cover of music.
struct Poster: View {
    let media: PlayerMedia
    var fits = true
    @State private var image: UIImage?

    var body: some View {
        GeometryReader { g in
            if let image {
                Image(uiImage: image).resizable().aspectRatio(contentMode: fits ? .fit : .fill)
                    .frame(width: g.size.width, height: g.size.height).clipped()
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task(id: media.id) {
            image = nil
            let made: UIImage? = if let picture = media.picture { await Pictures.shared.load(picture, side: 1200) } else { nil }
            var last = made
            if last == nil, let path = media.path { last = await Previews.shared.picture(of: path, side: 1200) }
            if !Task.isCancelled { image = last }
        }
    }
}

/// The line that is said now. On its own: it changes often, nothing else does.
private struct CaptionLine: View {
    let player: Player
    let size: Double
    /// Buttons are at the bottom: the line stands above them.
    let low: Bool
    let full: Bool
    let height: CGFloat

    var body: some View {
        if let line = player.line {
            let points = max(14, min(26, height * 0.052)) * size
            Text(line)
                .font(.system(size: points, weight: .medium))
                .multilineTextAlignment(.center)
                .foregroundStyle(.white)
                .padding(.horizontal, 10).padding(.vertical, 4)
                .background(.black.opacity(0.72), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                .padding(.horizontal, 24)
                .padding(.bottom, low ? (full ? 62 : 38) : (full ? 20 : 10))
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}

/// Touches are locked: only holding the button brings the player back.
private struct LockedLayer: View {
    let player: Player
    @State private var holding = false

    var body: some View {
        HStack(spacing: 10) {
            Icon("lock-closed", size: 20, grows: false)
            Text(t("Locked. Hold to unlock.")).type(.label)
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 18).frame(height: 48)
        .glassCapsule(.dark)
        .scaleEffect(holding ? 0.95 : 1)
        .opacity(holding ? 1 : 0.75)
        .contentShape(Capsule())
        .onLongPressGesture(minimumDuration: 0.6) {
            Haptics.shared.play(.hold)
            player.locked = false
        } onPressingChanged: { holding = $0 }
        .animation(.easeOut(duration: 0.12), value: holding)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
        .padding(.bottom, 18)
        .accessibilityElement()
        .accessibilityLabel(t("Unlock"))
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { player.locked = false }
        .accessibilityIdentifier("player.unlock")
    }
}
