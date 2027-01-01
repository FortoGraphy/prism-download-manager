import PrismCore
import PrismShared
import SwiftUI

/// The radar of Prism Send: this device in the middle, the others around it. While Prism looks for them a
/// light goes around, and light runs along the way to the one that is being sent to.
struct Radar: View {
    let devices: [Device]
    let transfers: [Transfer]
    let looking: Bool
    /// Changes with each look around; the light then goes on for its whole time.
    let round: Int
    let pick: (Device) -> Void
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.isShown) private var shown
    @Environment(\.scenePhase) private var phase
    @ScaledMetric(relativeTo: .caption) private var label = 34.0
    /// Since when the light goes around; nil: it rests.
    @State private var turns: Date?

    static let field = CGSize(width: 350, height: 340)
    /// The outer ring.
    static let far = 148.0
    /// Where the others stand, as angles and distances around the middle.
    static let places: [(angle: Double, far: Double)] = [(-133, 126), (-45, 128), (36, 124), (174, 112), (-90, 128)]
    static var most: Int { places.count }

    /// Seconds for one turn, which begins at the top.
    nonisolated static let turn = 4.0
    /// A screen that is left open shouldn't draw for good.
    static let patience = Duration.seconds(30)

    private struct Turn: Equatable { var on: Bool; var round: Int }

    var body: some View {
        GeometryReader { g in
            let k = g.size.width / Self.field.width
            let middle = CGPoint(x: g.size.width / 2, y: g.size.height / 2)
            let side = Self.far * 2 * k
            ZStack {
                Rings(k: k).position(middle)
                if let turns { Sweep(times: 60).frame(width: side, height: side).position(middle).id(turns).transition(.opacity) }
                ForEach(Array(devices.prefix(Self.most).enumerated()), id: \.element.id) { i, d in
                    if let t = running(d) { SendBeam(from: middle, to: Self.point(i, middle, k), start: 42, end: 34, color: theme.ray(i), inward: t.incoming) }
                }
                plate.position(middle)
                ForEach(Array(devices.prefix(Self.most).enumerated()), id: \.element.id) { i, d in
                    let at = Self.point(i, middle, k)
                    Node(device: d, color: theme.ray(i), transfer: running(d), angle: Self.places[i].angle, turns: turns) { pick(d) }
                        .position(x: at.x, y: at.y + label / 2)
                        .transition(calm ? .opacity : .scale(scale: 0.6).combined(with: .opacity))
                }
            }
            .animation(Moves.change(calm), value: devices.map(\.id))
        }
        .aspectRatio(Self.field.width / Self.field.height, contentMode: .fit)
        .frame(maxWidth: 420)
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .contain)
        .task(id: Turn(on: looking && shown && phase == .active && !calm, round: round)) {
            guard looking, shown, phase == .active, !calm else { return turns = nil }
            if turns == nil { withAnimation(.easeOut(duration: 0.4)) { turns = Date() } }
            try? await Task.sleep(for: Self.patience)
            if !Task.isCancelled { withAnimation(.easeOut(duration: 1.2)) { turns = nil } }
        }
    }

    /// This device.
    private var plate: some View {
        PrismMark(size: 42, white: theme.dark)
            .frame(width: 76, height: 76)
            .background { Circle().fill(theme.dark ? theme.overlay : theme.raised).shadow(color: theme.accent.opacity(theme.lightweight ? 0 : theme.dark ? 0.45 : 0.3), radius: 14) }
            .overlay { Circle().strokeBorder(theme.accent, lineWidth: 1.5) }
            .accessibilityHidden(true)
    }

    private func running(_ d: Device) -> Transfer? { transfers.first { !$0.over && $0.device == d.name } }

    static func point(_ i: Int, _ middle: CGPoint, _ k: Double) -> CGPoint {
        let p = places[i % places.count]
        return CGPoint(x: middle.x + cos(p.angle * .pi / 180) * p.far * k, y: middle.y + sin(p.angle * .pi / 180) * p.far * k)
    }

    /// Seconds until the light comes over this angle.
    nonisolated static func wait(for angle: Double, since: Date, now: Date = Date()) -> Double {
        let way = (angle + 90 - 360 * now.timeIntervalSince(since) / turn).truncatingRemainder(dividingBy: 360)
        return (way < 0 ? way + 360 : way) / 360 * turn
    }
}

/// What doesn't move: three rings, the cross and the marks around it.
private struct Rings: View {
    let k: Double
    @Environment(\.theme) private var theme

    var body: some View {
        let r = Radar.far * k, ink = theme.accent
        ZStack {
            Circle().fill(RadialGradient(colors: [ink.opacity(theme.dark ? 0.2 : 0.15), ink.opacity(theme.dark ? 0.05 : 0.04)], center: .center, startRadius: 0, endRadius: r))
            Path { p in
                p.move(to: CGPoint(x: 0, y: r))
                p.addLine(to: CGPoint(x: r * 2, y: r))
                p.move(to: CGPoint(x: r, y: 0))
                p.addLine(to: CGPoint(x: r, y: r * 2))
            }
            .stroke(ink.opacity(theme.dark ? 0.16 : 0.2), lineWidth: 1)
            Circle().stroke(ink.opacity(theme.dark ? 0.3 : 0.36), lineWidth: 1).padding(r * 0.5)
            Circle().stroke(ink.opacity(theme.dark ? 0.3 : 0.36), lineWidth: 1).padding(r * 0.25)
            Circle().stroke(ink.opacity(theme.dark ? 0.55 : 0.6), lineWidth: 1.2)
            marks(72, long: 5, r).foregroundStyle(ink.opacity(theme.dark ? 0.4 : 0.45))
            marks(12, long: 9, r).foregroundStyle(ink.opacity(theme.dark ? 0.75 : 0.8))
        }
        .frame(width: r * 2, height: r * 2)
        .accessibilityHidden(true)
    }

    /// Outside of the outer ring.
    private func marks(_ count: Int, long: Double, _ r: Double) -> some View {
        Path { p in
            for i in 0..<count {
                let a = Double(i) / Double(count) * 2 * .pi
                p.move(to: CGPoint(x: r + cos(a) * (r + 3), y: r + sin(a) * (r + 3)))
                p.addLine(to: CGPoint(x: r + cos(a) * (r + 3 + long), y: r + sin(a) * (r + 3 + long)))
            }
        }
        .stroke(style: StrokeStyle(lineWidth: 1.2, lineCap: .round))
    }
}

/// The radar for the introduction of Prism Send, with devices that everybody knows.
struct RadarPicture: View {
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.isShown) private var shown
    @Environment(\.scenePhase) private var phase
    /// The light goes around three times each time the picture comes, and never out of sight.
    @State private var turns = false
    private static let side = 188.0
    private static let around: [(icon: String, angle: Double)] = [("phone", -145), ("monitor", -38), ("phone", 62)]

    var body: some View {
        let r = Self.side / 2
        ZStack {
            Rings(k: r / Radar.far)
            if turns { Sweep(times: 3).frame(width: Self.side, height: Self.side).transition(.opacity) }
            ForEach(Array(Self.around.enumerated()), id: \.offset) { i, d in
                Icon(d.icon, size: 21, grows: false).foregroundStyle(theme.text)
                    .frame(width: 46, height: 46)
                    .background { Circle().fill(theme.dark ? theme.overlay : theme.raised).overlay(Circle().fill(theme.ray(i).opacity(theme.dark ? 0.24 : 0.16))) }
                    .overlay { Circle().strokeBorder(theme.ray(i), lineWidth: 1.5) }
                    .offset(x: cos(d.angle * .pi / 180) * r * 0.86, y: sin(d.angle * .pi / 180) * r * 0.86)
            }
            PrismMark(size: 34, white: theme.dark)
                .frame(width: 60, height: 60)
                .background { Circle().fill(theme.dark ? theme.overlay : theme.raised).shadow(color: theme.accent.opacity(theme.lightweight ? 0 : theme.dark ? 0.45 : 0.3), radius: 12) }
                .overlay { Circle().strokeBorder(theme.accent, lineWidth: 1.5) }
        }
        .task(id: shown && phase == .active && !calm) {
            guard shown, phase == .active, !calm else { return turns = false }
            withAnimation(.easeOut(duration: 0.4)) { turns = true }
            try? await Task.sleep(for: .seconds(Radar.turn * 3))
            if !Task.isCancelled { withAnimation(.easeOut(duration: 1.2)) { turns = false } }
        }
    }
}

/// The light that goes around. It is drawn once, and the system only turns the picture.
private struct Sweep: View {
    /// An end of its own, so nothing is ever drawn for good, whatever becomes of who shows it.
    let times: Int
    @State private var turned = false
    @Environment(\.theme) private var theme

    var body: some View {
        let most = theme.dark ? 0.5 : 0.36, begin = 290.0 / 360
        GeometryReader { g in
            let r = g.size.width / 2
            ZStack {
                Circle().fill(AngularGradient(
                    stops: [
                        .init(color: theme.accent.opacity(0), location: 0), .init(color: theme.accent.opacity(0), location: begin),
                        .init(color: theme.accent.opacity(most * 0.3), location: begin + (1 - begin) * 0.6), .init(color: theme.accent.opacity(most), location: 1),
                    ], center: .center
                ))
                // Its edge in front.
                Capsule().fill(LinearGradient(colors: [theme.accent.opacity(0.2), theme.accent], startPoint: .leading, endPoint: .trailing))
                    .frame(width: r, height: 2).offset(x: r / 2)
            }
            .drawingGroup()
        }
        .rotationEffect(.degrees(turned ? 270 : -90))
        .onAppear { withAnimation(.linear(duration: Radar.turn).repeatCount(times, autoreverses: false)) { turned = true } }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// A ring that goes out from a device once, when the light comes over it.
private struct Lit: View {
    let color: Color
    let angle: Double
    let turns: Date
    @State private var gone = false

    var body: some View {
        Circle().stroke(color, lineWidth: 2.5)
            .modifier(Growing(way: gone ? 1 : 0))
            .onAppear { withAnimation(.easeOut(duration: 0.9).delay(Radar.wait(for: angle, since: turns))) { gone = true } }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    private nonisolated struct Growing: ViewModifier, Animatable {
        var way: Double
        var animatableData: Double {
            get { way }
            set { way = newValue }
        }

        // Nothing of it before its time.
        func body(content: Content) -> some View { content.scaleEffect(1 + way * 0.8).opacity(way > 0 ? 1 - way : 0) }
    }
}

private struct SendBeam: View {
    let from: CGPoint
    let to: CGPoint
    let start: Double
    let end: Double
    let color: Color
    /// Something is coming: the light runs to the middle.
    let inward: Bool
    @Environment(\.calm) private var calm
    @Environment(\.isShown) private var shown
    @State private var phase = 0.0

    var body: some View {
        let (dx, dy) = (to.x - from.x, to.y - from.y)
        let long = max(1, hypot(dx, dy))
        let line = Path { p in
            p.move(to: CGPoint(x: from.x + dx * start / long, y: from.y + dy * start / long))
            p.addLine(to: CGPoint(x: to.x - dx * end / long, y: to.y - dy * end / long))
        }
        ZStack {
            line.stroke(color.opacity(0.5), style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
            if shown {
                line.stroke(color, style: StrokeStyle(lineWidth: 6, lineCap: .round, dash: [10, 14], dashPhase: calm ? 0 : phase))
                    .onAppear {
                        guard !calm else { return }
                        phase = 0
                        withAnimation(.linear(duration: 0.7).repeatForever(autoreverses: false)) { phase = inward ? 24 : -24 }
                    }
            }
        }
        .accessibilityHidden(true)
    }
}

private struct Node: View {
    static let side: CGFloat = 64
    let device: Device
    let color: Color
    let transfer: Transfer?
    let angle: Double
    let turns: Date?
    let action: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: action) {
            VStack(spacing: 6) {
                Icon(device.kind.icon, size: 27, grows: false).foregroundStyle(theme.text)
                    .frame(width: Self.side, height: Self.side)
                    // Nothing of the radar is seen through it.
                    .background { Circle().fill(theme.dark ? theme.overlay : theme.raised).overlay(Circle().fill(color.opacity(theme.dark ? 0.24 : 0.16))) }
                    .background { if let turns { Lit(color: color, angle: angle, turns: turns).id(turns) } }
                    .overlay { Circle().strokeBorder(color, lineWidth: 1.5) }
                    .overlay {
                        if let t = transfer, t.total > 0 {
                            Circle().trim(from: 0, to: min(1, Double(t.done) / Double(t.total))).stroke(color, style: StrokeStyle(lineWidth: 5, lineCap: .round)).rotationEffect(.degrees(-90)).padding(-4)
                        }
                    }
                    .overlay(alignment: .topTrailing) {
                        if device.favourite {
                            Icon("star", size: 13, grows: false).foregroundStyle(theme.warning).frame(width: 24, height: 24)
                                .background(theme.dark ? theme.overlay : theme.raised, in: Circle()).overlay(Circle().strokeBorder(color, lineWidth: 1.5)).offset(x: 5, y: -5)
                        }
                    }
                Text(device.name).type(.caption).fontWeight(.semibold).foregroundStyle(theme.text).lineLimit(1).truncationMode(.tail)
                    // The rings and the light go behind the name, too, and the way of a file isn't seen through it.
                    .padding(.horizontal, 6).background(theme.page.opacity(transfer == nil ? 0.7 : 0.95), in: Capsule()).frame(width: 112)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle())
        .deviceMenu(device)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Format.line(device.name, device.model, device.address))
        .accessibilityHint(t("Sends something to it"))
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("send.device.\(device.id)")
    }
}
