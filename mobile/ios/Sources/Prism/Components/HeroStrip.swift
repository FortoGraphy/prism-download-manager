import PrismCore
import PrismShared
import SwiftUI

/// The hero scrolled away: what runs in one line, with what can be done to all of it. Put it over
/// the list with `.folded(when:)`.
struct HeroStrip: View {
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.isShown) private var shown

    var body: some View {
        let a = store.activity(shown)
        let runs = !store.beams.isEmpty
        HStack(spacing: 10) {
            PrismMark(size: 26, white: theme.dark)
            VStack(alignment: .leading, spacing: 0) {
                Text(Format.speed(a.speed)).type(.strong, digits: true).contentTransition(.numericText())
                Text(Format.line(t("{count} downloads", ["count": a.downloading]), store.link.title)).type(.caption).foregroundStyle(theme.text2)
            }
            .lineLimit(1)
            .accessibilityElement(children: .combine)
            Spacer(minLength: 0)
            LimitMenu()
            IconButton(runs ? "pause" : "play", runs ? t("Pause all") : t("Start all"), kind: .accent) {
                if runs { await actions.pauseAll() } else { await actions.startAll() }
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, 6)
        .padding(.vertical, 4)
        .glassPlate(radius: 24)
    }
}

/// The quick limits from Settings.
struct LimitMenu: View {
    /// With a plate of its own, among the buttons of a header.
    var framed = false
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    var body: some View {
        let on = store.settings?.speedLimiter == true
        let now = store.settings?.speedLimit ?? 0
        Menu {
            MenuChoice(t("No limit"), on: !on) { set(nil) }
            ForEach(limits, id: \.self) { l in MenuChoice(Format.speed(l), on: on && l == now) { set(l) } }
        } label: {
            IconPlate(icon: "speed-limiter", kind: framed ? .framed : on ? .accent : .bare, dot: framed && on)
        }
        .accessibilityLabel(t("Quick limits"))
        .accessibilityValue(on ? Format.speed(now) : t("No limit"))
    }

    private var limits: [UInt64] {
        guard let s = store.settings else { return [] }
        return Array(Set(s.speedPresets + [s.speedLimit]).filter { $0 > 0 }).sorted(by: >)
    }

    private func set(_ limit: UInt64?) {
        Task {
            await actions.attempt {
                if let limit { try await store.set("downloads.speedLimit", .number(Double(limit))) }
                try await store.set("downloads.speedLimiterEnabled", .flag(limit != nil))
            }
        }
    }
}

extension View {
    /// Shows the strip at the top while the hero is out of sight.
    func folded(when away: Bool) -> some View { modifier(Folded(away: away)) }
}

private struct Folded: ViewModifier {
    let away: Bool
    @Environment(\.room) private var room
    @Environment(\.calm) private var calm

    func body(content: Content) -> some View {
        content.overlay(alignment: .top) {
            if away {
                HeroStrip().padding(.horizontal, room.margin - 8).padding(.top, 4)
                    .frame(maxWidth: 760 + 2 * room.margin)
                    .transition(calm ? .opacity : .opacity.combined(with: .move(edge: .top)))
            }
        }
        .animation(Moves.change(calm), value: away)
    }
}

/// Behind something in a scroll view: tells when less than `under` points of it can be seen.
struct ScrolledAway: View {
    let under: CGFloat
    @Binding var away: Bool

    var body: some View {
        GeometryReader { g in
            let left = g.frame(in: .scrollView(axis: .vertical)).maxY
            Color.clear.onChange(of: left < under, initial: true) { _, now in away = now }
        }
        .accessibilityHidden(true)
    }
}
