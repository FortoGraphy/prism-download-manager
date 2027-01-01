import PrismCore
import PrismShared
import SwiftUI

/// Where everything of the prism and its beams is, for a width and a number of beams. The numbers
/// come from the design, drawn 390 points wide; its picture begins
/// 106 points under the top of the screen.
nonisolated struct HeroPlan: Equatable {
    var width: CGFloat
    /// The text above a bar; it grows with the text size.
    var text: CGFloat = 42
    /// How high the numbers beside the prism are. Large ones push the bars down.
    var numbers: CGFloat = 76

    private var small: CGFloat { min(1, width / 390) }

    /// Set where only the prism itself is used, for another picture (choosing a quality).
    var centre: CGPoint?
    var size: CGFloat = 86

    /// The middle of the prism. On wide places it stands a little further in.
    var prism: CGPoint { centre ?? CGPoint(x: 124 * small + min(70, max(0, width - 390) * 0.2), y: 74) }
    var side: CGFloat { size * small }

    var top: CGPoint { CGPoint(x: prism.x, y: prism.y - side * 0.56) }
    var left: CGPoint { CGPoint(x: prism.x - side * 0.62, y: prism.y + side * 0.5) }
    var right: CGPoint { CGPoint(x: prism.x + side * 0.62, y: prism.y + side * 0.5) }

    /// Where the rays of the resting prism leave its left side.
    func fan(_ i: Int) -> CGPoint {
        let k = 0.42 + 0.1 * CGFloat(i)
        return CGPoint(x: top.x + (left.x - top.x) * k, y: top.y + (left.y - top.y) * k)
    }

    /// The white light: from the right edge, a little from above, onto the right side of the glass.
    var lightFrom: CGPoint { CGPoint(x: width, y: prism.y - side * 0.34) }
    var lightTo: CGPoint { CGPoint(x: prism.x + side * 0.27, y: prism.y - side * 0.06) }

    /// The numbers stand under the light.
    var numbersAt: CGPoint { CGPoint(x: prism.x + side * 0.84, y: 64) }

    /// The bars start and end here.
    var from: CGFloat { 62 }
    var to: CGFloat { max(160, width - 72) }

    var pitch: CGFloat { text + 46 }
    /// The first bar, 230 below the top of the design's picture.
    func bar(_ slot: CGFloat) -> CGFloat { max(188, numbersAt.y + numbers + 34) + text + pitch * slot }
    func height(_ count: Int) -> CGFloat {
        count == 0 ? max(left.y, numbersAt.y + numbers) + 26 : bar(CGFloat(count - 1)) + 24
    }

    /// Out of the prism's left side, down its own lane and along the row.
    func beam(slot: CGFloat, count: CGFloat, end: CGFloat) -> Path {
        let k = 0.95 - 0.8 * (0.16 + 0.66 * (slot + 0.5) / max(1, count))
        let start = CGPoint(x: top.x + (left.x - top.x) * k, y: top.y + (left.y - top.y) * k)
        let lane = from - 14 - 7 * slot
        let y = bar(slot)
        return Path { p in
            p.move(to: start)
            p.addCurve(
                to: CGPoint(x: lane, y: left.y + 26), control1: CGPoint(x: lane + 4, y: start.y + 10), control2: CGPoint(x: lane, y: start.y + 26)
            )
            p.addLine(to: CGPoint(x: lane, y: y - 12))
            p.addQuadCurve(to: CGPoint(x: lane + 12, y: y), control: CGPoint(x: lane, y: y))
            p.addLine(to: CGPoint(x: max(lane + 12, end), y: y))
        }
    }

    func end(_ fraction: CGFloat) -> CGFloat { from + (to - from) * min(1, max(0, fraction)) }
}

/// One running download as the hero shows it.
nonisolated struct HeroBeam: Identifiable, Equatable {
    var id: String
    /// Its colour (`Theme.ray`).
    var ray: Int
    /// 0…1; nil when the size isn't known.
    var fraction: Double?
    /// Bytes per second. Nothing flows at 0.
    var speed: UInt64
    /// It has just finished: the whole bar lights up before the row leaves.
    var finished = false

    fileprivate var megabytes: CGFloat { CGFloat(speed) / 1_048_576 }

    /// Only what can be seen: steps of a third of a percent, about a point on a phone, and whole MB/s,
    /// which decide how thick the beam is. The beam is drawn again only when one of them changes.
    static func seen(_ fraction: Double?) -> Double? { fraction.map { $0 >= 1 ? 1 : ($0 * 300).rounded(.down) / 300 } }
    static func seen(_ speed: UInt64) -> UInt64 { speed < 1 << 20 ? min(speed, 1) : (speed >> 20) << 20 }
}

/// What stands beside the prism.
nonisolated struct HeroText: Equatable {
    /// "25,3" and "MB/s".
    var number = ""
    var unit = ""
    /// Instead of the number, when there is none: "Ready", "Connecting", "Waiting for Wi-Fi".
    var title: String?
    /// "3 downloads · Wi-Fi".
    var hint = ""
    /// All of it in one sentence, for VoiceOver.
    var spoken = ""
}

/// The prism with a beam to every running download; each beam ends as that download's progress.
/// Without downloads the glass stands quietly and the text says so.
///
/// Beams and bars are shapes the system draws once per change. Only the light running through
/// them is drawn again and again, and only while something really downloads.
struct Hero<Row: View>: View {
    /// Which there are. How far and how fast each is, is asked by the small views that draw it (`now`),
    /// so news about one of them lays out neither the others nor the numbers.
    let beams: [HeroBeam]
    var now: (HeroBeam) -> HeroBeam = { $0 }
    let text: () -> HeroText
    /// No connection: the light fades.
    var dim = false
    /// Off when it isn't on the screen.
    var visible = true
    /// Under the numbers: what can be done with all of it.
    var below: AnyView?
    /// The name and numbers above a bar.
    @ViewBuilder let row: (HeroBeam) -> Row

    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.dynamicTypeSize) private var letters
    @State private var rowHeight: CGFloat = 42
    @State private var numbersHeight: CGFloat = 76

    var body: some View {
        // The largest letters need the whole width, for the numbers and for every name.
        if letters.isAccessibilitySize { stacked } else { picture }
    }

    /// One below the other: the glass, the numbers, and each download over its own bar.
    private var stacked: some View {
        VStack(alignment: .leading, spacing: 22) {
            GeometryReader { g in PrismGlass(plan: HeroPlan(width: g.size.width), lit: beams.contains { !$0.finished }, dim: dim, fan: beams.isEmpty) }
                .frame(height: 122)
                .padding(.horizontal, -20)
            HeroWords(text: text, width: 300)
            below
            ForEach(beams) { beam in
                VStack(alignment: .leading, spacing: 10) {
                    row(beam)
                    HeroBar(beam: beam, now: now)
                }
                .transition(.opacity)
            }
        }
        .padding(.horizontal, 20)
        .padding(.bottom, 14)
        .animation(Moves.change(calm), value: beams.map(\.id))
    }

    private var picture: some View {
        GeometryReader { g in
            let plan = HeroPlan(width: g.size.width, text: rowHeight, numbers: numbersHeight)
            ZStack(alignment: .topLeading) {
                lines(plan).opacity(dim ? 0.25 : 1).accessibilityHidden(true)
                PrismGlass(plan: plan, lit: beams.contains { !$0.finished }, dim: dim, fan: beams.isEmpty)
                numbers(plan)
                ForEach(Array(beams.enumerated()), id: \.element.id) { i, beam in
                    row(beam)
                        .fixedSize(horizontal: false, vertical: true)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { if $0 > 1 { rowHeight = max(42, $0) } }
                        .frame(width: plan.width - plan.from - 14, height: plan.text, alignment: .bottom)
                        .offset(x: plan.from, y: plan.bar(CGFloat(i)) - 10 - plan.text)
                        .transition(.opacity)
                }
            }
            .animation(Moves.change(calm), value: beams.map(\.id))
        }
        .frame(height: HeroPlan(width: 390, text: rowHeight, numbers: numbersHeight).height(beams.count))
    }

    private func lines(_ plan: HeroPlan) -> some View {
        ZStack(alignment: .topLeading) {
            ForEach(Array(beams.enumerated()).reversed(), id: \.element.id) { i, beam in
                BeamLine(plan: plan, slot: CGFloat(i), count: CGFloat(beams.count), said: beam, now: now)
            }
            if visible, !calm, !dim { BeamFlow(plan: plan, said: beams, now: now) }
        }
    }

    private func numbers(_ plan: HeroPlan) -> some View {
        let width = max(80, plan.width - plan.numbersAt.x - 20)
        return VStack(alignment: .leading, spacing: 8) {
            HeroWords(text: text, width: width)
            below
        }
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { numbersHeight = max(76, $0) }
            .frame(width: width)
            .offset(x: plan.numbersAt.x, y: plan.numbersAt.y)
    }

}

/// The bar under a download when the letters are the largest.
private struct HeroBar: View {
    let beam: HeroBeam
    let now: (HeroBeam) -> HeroBeam
    @Environment(\.theme) private var theme

    var body: some View {
        let beam = now(beam)
        ProgressBeam(fraction: beam.finished ? 1 : beam.fraction, color: theme.ray(beam.ray), height: 6, active: beam.speed > 0)
    }
}

/// What stands beside the prism: the speed of all of it, or a word.
private struct HeroWords: View {
    let text: () -> HeroText
    let width: CGFloat
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        let text = text()
        VStack(alignment: .leading, spacing: 1) {
            if let title = text.title {
                Text(title).font(TextStyle.title.font(title, within: width, scale: theme.scale, letters: letters)).tracking(-0.6)
                    .lineLimit(title.contains(" ") ? 2 : 1).minimumScaleFactor(0.5)
            } else {
                // One text, so both stand on the same line at every size.
                (Text(text.number).font(TextStyle.hero.font(scale: theme.scale, letters: letters).monospacedDigit()).tracking(-1.2 * theme.scale)
                    // As wide as a digit: a plain space is drawn closer to some of them, "33.1MB/s".
                    + Text("\u{2007}").font(TextStyle.caption.font(scale: theme.scale))
                    + Text(text.unit).font(TextStyle.headline.font(scale: theme.scale)).foregroundStyle(theme.text2))
                .lineLimit(1)
                .minimumScaleFactor(0.45)
            }
            Text(text.hint).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(3).minimumScaleFactor(0.8)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement()
        .accessibilityLabel(text.spoken)
        .accessibilityAddTraits(.updatesFrequently)
    }
}

nonisolated private struct BeamShape: Shape {
    var plan: HeroPlan
    var slot: CGFloat
    var count: CGFloat
    var fraction: CGFloat

    var animatableData: AnimatablePair<CGFloat, AnimatablePair<CGFloat, CGFloat>> {
        get { AnimatablePair(fraction, AnimatablePair(slot, count)) }
        set { (fraction, slot, count) = (newValue.first, newValue.second.first, newValue.second.second) }
    }

    func path(in _: CGRect) -> Path { plan.beam(slot: slot, count: count, end: plan.end(fraction)) }
}

/// The empty part of a bar, or the mark at the end of the beam.
nonisolated private struct BarShape: Shape {
    var plan: HeroPlan
    var slot: CGFloat
    var mark: CGFloat?

    var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { AnimatablePair(slot, mark ?? 0) }
        set {
            slot = newValue.first
            if mark != nil { mark = newValue.second }
        }
    }

    func path(in _: CGRect) -> Path {
        let y = plan.bar(slot)
        return Path { p in
            if let mark {
                let x = plan.end(mark)
                p.move(to: CGPoint(x: x, y: y - 6))
                p.addLine(to: CGPoint(x: x, y: y + 6))
            } else {
                p.move(to: CGPoint(x: plan.from, y: y))
                p.addLine(to: CGPoint(x: plan.to, y: y))
            }
        }
    }
}

private struct BeamLine: View {
    let plan: HeroPlan
    let slot: CGFloat
    let count: CGFloat
    let said: HeroBeam
    let now: (HeroBeam) -> HeroBeam

    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    /// A new beam shoots out of the prism.
    @State private var reach: CGFloat = 0

    var body: some View {
        let beam = now(said)
        let color = theme.ray(beam.ray)
        let fraction = beam.finished ? 1 : CGFloat(beam.fraction ?? 1)
        let line = BeamShape(plan: plan, slot: slot, count: count, fraction: fraction).trim(from: 0, to: reach)
        let width = min(6, max(3, 2.6 + beam.megabytes / 5))
        ZStack {
            BarShape(plan: plan, slot: slot).stroke(theme.track, style: round(5))
            line.stroke(color.opacity(theme.lightweight ? 0 : beam.finished ? 0.45 : 0.2), style: round(beam.finished ? 15 : max(9, 9 + beam.megabytes / 4)))
            line.stroke(color.opacity(beam.fraction == nil && !beam.finished ? 0.45 : 1), style: round(beam.finished ? 6 : width))
            if beam.finished, !theme.lightweight { line.stroke(.white.opacity(theme.dark ? 0.75 : 0.55), style: round(2)) }
            if beam.fraction != nil, !beam.finished {
                BarShape(plan: plan, slot: slot, mark: fraction)
                    .stroke(theme.dark ? .white : RGBA.ink.color, style: round(3))
                    .opacity(reach < 1 ? 0 : 1)
            }
        }
        .animation(Moves.change(calm), value: beam.finished)
        .transition(.opacity)
        .onAppear { withAnimation(calm ? nil : .easeOut(duration: Pace.slow)) { reach = 1 } }
    }

    private func round(_ width: CGFloat) -> StrokeStyle { StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round) }
}

/// The light running along the beams, faster on faster ones. Fifteen pictures a second, and only
/// while somebody is there to see it: after ten seconds without a touch, and under a sheet, the
/// light stands in the beams.
private struct BeamFlow: View {
    let plan: HeroPlan
    let said: [HeroBeam]
    let now: (HeroBeam) -> HeroBeam
    @Environment(\.scenePhase) private var phase
    @Environment(Navigation.self) private var nav: Navigation?
    private let stir = Stir.shared
    @State private var time = Date.now.timeIntervalSinceReferenceDate

    var body: some View {
        let beams = said.map(now), flows = beams.contains { $0.speed > 0 }
        let runs = flows && stir.awake && phase == .active && nav?.sheet == nil
        // Its own steps instead of a `TimelineView`: when that one paused, the whole screen stayed undrawn
        // on iOS 18 until the next touch.
        SwiftUI.Group {
            Canvas { c, _ in
                let now = time
                for (i, beam) in beams.enumerated() where beam.speed > 0 && !beam.finished {
                    let round = max(1.1, 3.4 - Double(beam.megabytes) / 8)
                    let at = 72 * (1 - now.truncatingRemainder(dividingBy: round) / round)
                    let path = plan.beam(slot: CGFloat(i), count: CGFloat(beams.count), end: plan.end(CGFloat(beam.fraction ?? 1)) - 4)
                    c.stroke(path, with: .color(.white.opacity(0.75)), style: StrokeStyle(lineWidth: 1.6, lineCap: .round, dash: [3, 69], dashPhase: at))
                }
            }
        }
        .opacity(flows ? 1 : 0)
        .allowsHitTesting(false)
        .task(id: runs) {
            while runs, !Task.isCancelled {
                time = Date.now.timeIntervalSinceReferenceDate
                try? await Task.sleep(for: .milliseconds(66))
            }
        }
    }
}

/// The glass itself and the white light that comes into it.
struct PrismGlass: View {
    let plan: HeroPlan
    /// Something downloads: more light.
    let lit: Bool
    /// No connection: hardly any.
    var dim = false
    /// Nothing runs: the light only falls apart into its colours, short and faint, as if at rest.
    var fan = false

    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        let dark = theme.dark
        let glass: RGBA = dark ? .white : theme.accents.solid
        let light: RGBA = dark ? .white : RGBA(hex: "#4a4f5c")!
        ZStack {
            if !theme.lightweight {
                RadialGradient(
                    colors: [theme.accents.solid.opacity(dark ? 0.42 : 0.24).color, theme.accents.solid.opacity(0).color],
                    center: .center, startRadius: 0, endRadius: plan.side
                )
                .frame(width: plan.side * 2, height: plan.side * 2)
                .position(plan.prism)
                .opacity(lit ? 1 : 0.6)
            }
            Path { p in
                p.move(to: plan.lightFrom)
                p.addLine(to: plan.lightTo)
            }
            .stroke(
                LinearGradient(
                    colors: [light.opacity(0).color, light.color],
                    startPoint: .trailing, endPoint: UnitPoint(x: plan.lightTo.x / max(1, plan.width), y: 0.5)
                ),
                style: StrokeStyle(lineWidth: 4, lineCap: .round)
            )
            .opacity(dim ? 0.12 : lit ? 1 : 0.7)
            // Its own stack: the rays lie over each other, not in a row.
            ZStack { ForEach(0..<5, id: \.self) { i in
                let from = plan.fan(i), to = CGPoint(x: plan.left.x - plan.side * 0.95, y: from.y + plan.side * (0.03 + 0.11 * CGFloat(i)))
                Path { p in
                    p.move(to: from)
                    p.addLine(to: to)
                }
                .stroke(
                    LinearGradient(colors: [theme.ray(i), theme.ray(i).opacity(0)], startPoint: UnitPoint(x: from.x / max(1, plan.width), y: 0.5), endPoint: UnitPoint(x: to.x / max(1, plan.width), y: 0.5)),
                    style: StrokeStyle(lineWidth: 3, lineCap: .round)
                )
            } }
            .opacity(fan ? dim ? 0.12 : dark ? 0.7 : 0.55 : 0)
            triangle.fill(RGBA(hex: dark ? "#0b0c12" : "#f0f1f5")!.opacity(0.78).color)
            triangle.fill(LinearGradient(
                stops: [
                    .init(color: glass.opacity(0.46).color, location: 0),
                    .init(color: glass.opacity(0.08).color, location: 0.5),
                    .init(color: glass.opacity(0.26).color, location: 1),
                ],
                startPoint: UnitPoint(x: (plan.left.x) / max(1, plan.width), y: plan.top.y / 200),
                endPoint: UnitPoint(x: plan.right.x / max(1, plan.width), y: plan.right.y / 200)
            ))
            .frame(height: 200, alignment: .top)
            .frame(maxHeight: .infinity, alignment: .top)
            triangle.stroke(glass.opacity(0.85).color, style: StrokeStyle(lineWidth: 2, lineJoin: .round))
        }
        .animation(Moves.change(calm), value: lit)
        .animation(Moves.change(calm), value: dim)
        // It flows over into the beam of the first download.
        .animation(calm ? .easeOut(duration: 0.1) : .easeInOut(duration: 0.45), value: fan)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private var triangle: Path {
        Path { p in
            p.move(to: plan.top)
            p.addLine(to: plan.right)
            p.addLine(to: plan.left)
            p.closeSubpath()
        }
    }
}

// ----- with the app's data

/// The beams as the screen shows them. One that has finished stays for a moment: it runs to its
/// end and lights up, and only then its row goes over to the list.
@Observable
final class HeroStage {
    private(set) var beams: [Beam] = []
    private(set) var finished: Set<String> = []
    @ObservationIgnored private var leaving: [String: Task<Void, Never>] = [:]
    /// How long the light stays.
    static let glow = Duration.milliseconds(750)

    /// `calm`: nothing lingers.
    func follow(_ running: [Beam], calm: Bool, completed: (String) -> Bool) {
        var next: [Beam] = []
        for old in beams {
            if let now = running.first(where: { $0.id == old.id }) {
                next.append(now)
                back(old.id)
            } else if finished.contains(old.id) {
                next.append(old)
            } else if !calm, completed(old.id) {
                next.append(old)
                finished.insert(old.id)
                leaving[old.id] = Task { [weak self] in
                    try? await Task.sleep(for: Self.glow)
                    if !Task.isCancelled { self?.leave(old.id) }
                }
            }
        }
        for new in running where !next.contains(where: { $0.id == new.id }) { next.append(new) }
        // Never more than there are places: what only glows gives way.
        while next.count > 4, let at = next.firstIndex(where: { finished.contains($0.id) }) {
            back(next[at].id)
            next.remove(at: at)
        }
        if next != beams { beams = next }
    }

    private func back(_ id: String) {
        leaving.removeValue(forKey: id)?.cancel()
        if finished.contains(id) { finished.remove(id) }
    }

    private func leave(_ id: String) {
        back(id)
        beams.removeAll { $0.id == id }
    }
}

/// The hero of the Downloads screen: what runs right now, straight from `PrismStore`.
struct DownloadsHero: View {
    let stage: HeroStage
    var visible = true
    /// While downloads are being picked: which are.
    var picked: Set<String>?
    /// Tapping a row.
    var open: (Item) -> Void = { _ in }

    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.isShown) private var shown

    /// How it goes with one; the last known while this screen isn't seen.
    private func progress(_ id: String) -> Progress? { store.live(id).progress(shown) }

    var body: some View {
        Hero(
            beams: stage.beams.map { HeroBeam(id: $0.id, ray: $0.ray, speed: 0, finished: stage.finished.contains($0.id)) },
            now: { b in
                let p = progress(b.id)
                return HeroBeam(id: b.id, ray: b.ray, fraction: HeroBeam.seen(store.item(b.id)?.fraction(p)), speed: HeroBeam.seen(p?.speed ?? 0), finished: b.finished)
            },
            text: { words(store.activity(shown)) }, dim: store.link == .offline, visible: visible, below: all.map { AnyView($0) }
        ) { beam in
            if let item = store.item(beam.id) { HeroRow(item: item, picked: picked.map { $0.contains(item.id) }, open: { open(item) }) }
        }
    }

    /// Two and more run: all of them can be stopped at once. Everything stands: all of it goes on.
    private var all: (some View)? {
        let runs = store.items.count { !$0.trashed && ($0.isRunning || $0.status == .queued) }
        let stands = store.items.filter { !$0.trashed && $0.status.canStart && $0.status != .failed }.count
        let pause = runs > 1
        return pause || runs == 0 && stands > 1 ? ActionButton(pause ? t("Pause all") : t("Resume all"), icon: pause ? "pause" : "play", kind: .secondary, small: true) { [actions] in
            if pause { await actions.pauseAll() } else { await actions.startAll() }
        }
        .accessibilityIdentifier("all") : nil
    }

    private func words(_ a: Activity) -> HeroText {
        let limit = store.settings?.speedLimiter == true ? t("Limited to {speed}", ["speed": Format.speed(store.settings?.speedLimit)]) : nil
        // Prism itself rests, but the system still downloads something for it.
        let system = store.items.count { $0.hold == .system }
        if a.downloading == 0 {
            let paused = store.items.count { !$0.trashed && $0.status == .paused && $0.hold == nil }
            let title = system > 0 ? t("The system is downloading") : store.link == .offline ? store.link.title : waiting ?? (paused > 0 ? t("Paused") : t("Ready"))
            // Nothing to do here: then it says how to begin.
            let rests = system == 0 && waiting == nil && paused == 0 && store.link != .offline
            return HeroText(
                title: title,
                hint: rests ? t("Share a link here from any app, or paste it with +") : Format.line(system + paused > 0 ? t("{count} downloads", ["count": max(system, paused)]) : nil, store.link == .offline ? nil : store.link.title, limit),
                spoken: [title, store.link.title].joined(separator: ", ")
            )
        }
        let speed = Format.speedParts(a.speed)
        let slow = a.speed < 1024 && !stage.beams.contains { progress($0.id)?.status == .downloading }
        return HeroText(
            number: speed.number, unit: speed.unit,
            title: slow ? busy : nil,
            hint: Format.line(t("{count} downloads", ["count": a.downloading]), store.link.title, limit),
            spoken: [spokenActivity(a), slow ? busy : nil, store.link.title].compactMap { $0 }.joined(separator: ", ")
        )
    }

    /// Nothing comes yet, or a video is being put together.
    private var busy: String {
        let all = stage.beams.compactMap { store.item($0.id) }
        if !all.isEmpty, all.allSatisfy({ (progress($0.id)?.status ?? $0.status) == .retrying }) { return t("Retrying") }
        // The tools for videos call it processing also before the first byte.
        let works = all.allSatisfy { i in
            let p = progress(i.id)
            return (p?.status ?? i.status) == .processing && !i.looks(p)
        }
        return !all.isEmpty && works ? t("Processing") : t("Connecting")
    }

    /// Why nothing runs although something wants to.
    private var waiting: String? { store.items.first { !$0.trashed && $0.hold != nil && $0.hold != .system }?.look().title }
}

/// A running download above its bar: its name, and below it how far it is and how fast.
struct HeroRow: View {
    @Held var item: Item
    /// Whether it is picked; nil while nothing is being picked.
    var picked: Bool?
    let open: () -> Void

    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            Button(action: open) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(item.title).type(.strong).lineLimit(letters.isAccessibilitySize ? 2 : 1).truncationMode(.middle)
                    // Numbers change at once: when something else moves, an old one would show through.
                    RowFacts(item: item).type(.caption, digits: true).foregroundStyle(theme.text2).contentTransition(.identity)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityElement()
            .modifier(SpokenRow(item: item))
            .accessibilityAddTraits(picked == true ? [.isButton, .isSelected] : .isButton)
            .accessibilityIdentifier("item.\(item.id)")
            if let picked {
                // As large as the button in its place.
                Button(action: open) { CheckMark(on: picked).frame(width: 44, height: 44).contentShape(Rectangle()) }.buttonStyle(PressStyle()).accessibilityHidden(true)
            } else {
                MainActionButton(item: item)
            }
        }
    }
}
