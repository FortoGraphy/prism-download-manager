import PrismCore
import PrismShared
import SwiftUI

/// Where in the video it is. The finger moves it, with the time and the chapter above it.
struct SeekBar: View {
    let player: Player
    /// The finger is on it: controls stay.
    var touched: (Bool) -> Void = { _ in }
    @State private var held = false
    /// Also when the system takes the touch away, which ends no gesture.
    @GestureState private var down = false
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme
    @Environment(\.onPage) private var onPage

    var body: some View {
        let clock = player.clock
        let ink: Color = onPage ? theme.accent : .white
        GeometryReader { g in
            let w = max(1, g.size.width)
            ZStack(alignment: .leading) {
                Capsule().fill(ink.opacity(onPage ? 0.16 : 0.32)).frame(height: 4)
                if clock.length > 0, clock.loaded > 0 {
                    Capsule().fill(ink.opacity(onPage ? 0.14 : 0.3)).frame(width: w * min(1, clock.loaded / clock.length), height: 4)
                }
                Capsule().fill(ink).frame(width: w * clock.fraction, height: 4)
                if let media = player.media, clock.length > 0 {
                    // What is jumped over has the colour of a warning.
                    ForEach(Array(media.skips.enumerated()), id: \.offset) { _, s in
                        Rectangle().fill(theme.warning).frame(width: max(2, w * (s.end - s.start) / clock.length), height: 4).offset(x: w * s.start / clock.length)
                    }
                    ForEach(Array(media.chapters.dropFirst().enumerated()), id: \.offset) { _, c in
                        Rectangle().fill(onPage ? theme.page : .black).frame(width: 2, height: 4).offset(x: w * min(1, c.start / clock.length) - 1)
                    }
                }
                Circle().fill(ink).frame(width: 18, height: 18)
                    .scaleEffect(held && !calm ? 1.3 : 1)
                    .offset(x: w * clock.fraction - 9)
                    .animation(Moves.quick(calm), value: held)
            }
            .frame(maxHeight: .infinity)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .updating($down) { _, down, _ in down = true }
                    .onChanged { v in
                        if !held {
                            held = true
                            touched(true)
                        }
                        player.drag(to: v.location.x / w)
                    }
                    .onEnded { _ in end() }
            )
            .overlay(alignment: .topLeading) { if held { bubble(w) } }
        }
        .frame(height: 44)
        .disabled(!player.canSeek)
        .opacity(player.canSeek ? 1 : 0.5)
        .onDisappear { end() }
        .onChange(of: down) { if !down { end() } }
        .accessibilityElement()
        .accessibilityLabel(t("Position"))
        .accessibilityValue(t("{time} of {total}", ["time": Format.clock(clock.time), "total": Format.clock(clock.length)]))
        .accessibilityAdjustableAction { way in player.skip(way == .increment ? player.step : -player.step) }
        .accessibilityIdentifier("player.position")
    }

    private func end() {
        guard held else { return }
        held = false
        touched(false)
        player.drop()
    }

    private func bubble(_ w: CGFloat) -> some View {
        let clock = player.clock
        let chapter = player.media?.chapters.last { $0.start <= clock.shown }
        return VStack(spacing: 1) {
            Text(Format.clock(clock.shown)).type(.label, digits: true).fontWeight(.semibold)
            if let chapter { Text(chapter.title).type(.tiny).lineLimit(1) }
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(.black.opacity(0.8), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .frame(maxWidth: 200)
        .fixedSize(horizontal: false, vertical: true)
        .frame(width: 200)
        .offset(x: min(max(-46, w * clock.fraction - 100), w - 146), y: chapter == nil ? -30 : -46)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
