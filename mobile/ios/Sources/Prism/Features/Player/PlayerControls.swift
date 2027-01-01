import PrismCore
import PrismShared
import SwiftUI

private struct OnPageKey: EnvironmentKey { static let defaultValue = false }

extension EnvironmentValues {
    /// The player's controls stand on a light page (a song in the light theme), not over a film.
    var onPage: Bool {
        get { self[OnPageKey.self] }
        set { self[OnPageKey.self] = newValue }
    }
}

/// A round button over the picture.
struct RoundButton: View {
    let label: String
    var icon: String?
    var text: String?
    var side: CGFloat = 52
    var iconSize: CGFloat = 24
    let action: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.onPage) private var onPage

    var body: some View {
        Button(action: action) {
            ZStack {
                if let icon { Icon(icon, size: iconSize, grows: false) }
                if let text { Text(text).font(.system(size: 14, weight: .semibold)).monospacedDigit() }
            }
            .foregroundStyle(onPage ? theme.text : .white)
            .frame(width: side, height: side)
            .glassCircle(onPage ? .control : .dark)
            .contentShape(Circle())
        }
        .buttonStyle(PressStyle(scale: 0.92))
        .accessibilityLabel(label)
    }
}

/// A small one at the edge of the picture.
struct EdgeButton: View {
    let label: String
    var icon: String?
    var text: String?
    var on = false
    let action: () -> Void

    var body: some View {
        Button(action: action) { EdgePlate(icon: icon, text: text, on: on) }
            .buttonStyle(PressStyle())
            .accessibilityLabel(label)
            .accessibilityAddTraits(on ? .isSelected : [])
    }
}

struct EdgePlate: View {
    var icon: String?
    var text: String?
    var on = false
    @Environment(\.theme) private var theme
    @Environment(\.onPage) private var onPage

    var body: some View {
        ZStack {
            if let icon { Icon(icon, size: 22, grows: false) }
            if let text { Text(text).font(.system(size: 14, weight: .semibold)).monospacedDigit().lineLimit(1).fixedSize() }
        }
        .foregroundStyle(onPage ? theme.text : .white)
        .shadow(color: .black.opacity(onPage ? 0 : 0.5), radius: 3)
        .frame(minWidth: 44, minHeight: 44)
        .background { if on { RoundedRectangle(cornerRadius: 13, style: .continuous).fill(onPage ? theme.selected : .white.opacity(0.24)) } }
        .contentShape(Rectangle())
    }
}

/// "1×", "1,5×".
func speedText(_ speed: Double) -> String {
    let digits = speed == speed.rounded() ? 0 : speed * 10 == (speed * 10).rounded() ? 1 : 2
    return Format.number(speed, digits: digits) + "×"
}

/// Back, play and forward. Bigger and always there below the fold of a folding phone.
struct PlayButtons: View {
    let player: Player
    var width: CGFloat = 390
    var used: () -> Void = {}
    @Environment(\.theme) private var theme
    @Environment(\.onPage) private var onPage

    var body: some View {
        // Seconds in the names of the buttons, as the settings have them.
        let step = Int(player.step)
        let list = player.queue.count > 1
        let taken: CGFloat = 64 + 2 * 52 + (list ? 2 * 44 : 0)
        let gap = min(26, max(6, (width - taken - 16) / (list ? 4 : 2)))
        HStack(spacing: gap) {
            if list {
                EdgeButton(label: t("Previous"), icon: "track-previous") { player.previous(); used() }.disabled(!player.canSeek && !player.hasPrevious)
            }
            RoundButton(label: t("{count} seconds back", ["count": step]), text: "−\(step)") { player.skip(-player.step); used() }
                .opacity(player.canSeek ? 1 : 0.4).disabled(!player.canSeek)
            play
            RoundButton(label: t("{count} seconds forward", ["count": step]), text: "+\(step)") { player.skip(player.step); used() }
                .opacity(player.canSeek ? 1 : 0.4).disabled(!player.canSeek)
            if list {
                EdgeButton(label: t("Next"), icon: "track-next") { player.next(); used() }.opacity(player.hasNext ? 1 : 0.35).disabled(!player.hasNext)
            }
        }
    }

    private var play: some View {
        let waits = player.state == .waiting || player.state == .opening
        let over = player.state == .ended
        return RoundButton(label: over ? t("Play again") : player.isOn ? t("Pause") : t("Play"), icon: waits ? nil : over ? "retry" : player.isOn ? "pause" : nil, side: 64, iconSize: 30) {
            player.toggle()
            used()
        }
        .overlay { if waits { ProgressView().controlSize(.large).tint(onPage ? theme.text : .white).environment(\.colorScheme, onPage ? .light : .dark).allowsHitTesting(false) } else if !over, !player.isOn { PlayMark().fill(onPage ? theme.text : .white).frame(width: 22, height: 25).offset(x: 2).allowsHitTesting(false).accessibilityHidden(true) } }
        .accessibilityIdentifier("player.play")
        .accessibilityValue(waits ? t("Loading") : "")
    }
}

/// A triangle with soft corners: Prism's icon for playing has its own circle, and here is one already.
nonisolated private struct PlayMark: Shape {
    func path(in r: CGRect) -> Path {
        let round = r.width * 0.14
        let points = [CGPoint(x: r.minX, y: r.minY), CGPoint(x: r.maxX, y: r.midY), CGPoint(x: r.minX, y: r.maxY)]
        return Path { p in
            p.move(to: CGPoint(x: r.minX, y: r.midY))
            for n in 0..<3 { p.addArc(tangent1End: points[n], tangent2End: points[(n + 1) % 3], radius: round) }
            p.closeSubpath()
        }
    }
}

/// Captions, speed, sound and the rest, at the top right.
struct TopButtons: View {
    let player: Player
    var open: (PlayerOptions.Page) -> Void
    var used: () -> Void = {}

    var body: some View {
        HStack(spacing: 0) {
            if player.hasPicture {
                EdgeButton(label: t("Captions"), icon: "subtitle", on: player.caption != .off) { open(.captions) }
                    .accessibilityIdentifier("player.captions")
            }
            if !player.live {
                EdgeButton(label: t("Playback speed: {speed}", ["speed": speedText(player.speed)]), text: speedText(player.speed), on: player.speed != 1) { open(.speed) }
                    .accessibilityIdentifier("player.speed")
            }
            EdgeButton(label: player.muted ? t("Turn the sound on") : t("Mute"), icon: player.muted ? "sound-off" : "sound", on: player.muted) {
                player.set(muted: !player.muted)
                used()
            }
            EdgeButton(label: t("Playback"), icon: "settings") { open(.all) }.accessibilityIdentifier("player.more")
        }
    }
}

/// The time, the slider and the full screen.
struct TimeRow: View {
    let player: Player
    var full: (() -> Void)?
    var touched: (Bool) -> Void = { _ in }
    @Environment(\.theme) private var theme
    @Environment(\.onPage) private var onPage

    var body: some View {
        HStack(spacing: 10) {
            if player.live {
                Button { player.goLive() } label: {
                    HStack(spacing: 6) {
                        Circle().fill(.red).frame(width: 8, height: 8)
                        Text(t("Live")).font(.system(size: 13, weight: .semibold))
                    }
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
                if player.canSeek { SeekBar(player: player, touched: touched) } else { Spacer(minLength: 0) }
            } else {
                Times(clock: player.clock, end: false)
                SeekBar(player: player, touched: touched)
                Times(clock: player.clock, end: true)
            }
            if let full {
                EdgeButton(label: player.full ? t("Leave the full screen") : t("Full screen"), icon: player.full ? "full-screen-exit" : "full-screen", action: full)
                    .accessibilityIdentifier("player.full")
            }
        }
        .foregroundStyle(onPage ? theme.text : .white)
    }

    /// On its own: it changes every second, the rest of the row doesn't.
    private struct Times: View {
        let clock: PlayerClock
        let end: Bool
        @Environment(\.onPage) private var onPage

        var body: some View {
            Text(clock.length > 0 || !end ? Format.clock(end ? clock.length : clock.shown) : "–:––")
                .font(.system(size: 12, weight: .semibold)).monospacedDigit().lineLimit(1).fixedSize()
                .shadow(color: .black.opacity(onPage ? 0 : 0.6), radius: 2)
                .accessibilityHidden(true)
        }
    }
}
