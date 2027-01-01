import AVFoundation
import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The part of a video that becomes a GIF, in seconds. It keeps to whole ones, as the times on the
/// screen do; only the end of the video is where it really is.
nonisolated struct ClipPart: Equatable, Sendable {
    /// What a finger or a step moves.
    enum Grip: Sendable { case start, end, whole }

    static let shortest = 1.0
    /// What a video that is longer than a GIF can be begins with, and one whose length nobody knows gets.
    static let first = 10.0

    let length: Double
    let longest: Double
    private(set) var start = 0.0
    private(set) var end: Double

    init(of length: Double, longest: Double) {
        self.length = length
        self.longest = longest
        end = length <= longest ? length : min(Self.first, longest)
    }

    /// Not another second fits in, although the video has more.
    var isFull: Bool { length > longest && end.rounded(.up) - start >= longest }

    var from: String { Format.clock(start) }
    var to: String { Format.clock(end) }
    /// From the times as they are shown, so that they always agree.
    var span: String { Format.eta(UInt64(max(1, end.rounded() - start))) }
    var text: String { t("{from} – {to} · {length}", ["from": from, "to": to, "length": span]) }

    /// The place in the video a grip is about.
    func place(_ grip: Grip) -> Double { grip == .end ? end : start }

    /// It stops a second before the other end, or takes that one along where a GIF would be too long.
    mutating func move(_ grip: Grip, to place: Double) {
        guard place.isFinite, length > Self.shortest else { return }
        switch grip {
        case .start:
            start = min(max(0, place.rounded()), (end - Self.shortest).rounded(.down))
            end = min(end, start + longest)
        case .end:
            end = max(near(place), start + Self.shortest)
            start = max(start, (end - longest).rounded(.up))
        case .whole:
            let span = (end - start).rounded(.up)
            // At the end of the video it may lose a piece of a second, but is never under one.
            let last = max(0, min((length - span).rounded(.up), (length - Self.shortest).rounded(.down)))
            start = min(max(0, place.rounded()), last)
            end = min(start + span, length)
        }
    }

    /// The next whole second or the end of the video, whichever is nearer.
    private func near(_ place: Double) -> Double {
        guard place < length else { return length }
        let low = max(0, place).rounded(.down), high = min(low + 1, length)
        return place - low < high - place ? low : high
    }

    mutating func step(_ grip: Grip, _ by: Double) { move(grip, to: place(grip) + by) }

    func can(_ grip: Grip, _ by: Double) -> Bool {
        var next = self
        next.step(grip, by)
        return next != self
    }

    /// The whole of it has somewhere to go.
    var moves: Bool { can(.whole, 1) || can(.whole, -1) }

    /// The part as a text, to be there again when the app was ended meanwhile; only for the same video.
    func kept(for name: String) -> String { "\(name)|\(length)|\(start)|\(end)" }

    mutating func take(_ kept: String, for name: String) {
        let head = "\(name)|\(length)|"
        guard kept.hasPrefix(head) else { return }
        let two = kept.dropFirst(head.count).split(separator: "|").compactMap { Double($0) }
        guard two.count == 2 else { return }
        move(.end, to: two[1])
        move(.start, to: two[0])
        move(.end, to: two[1])
    }

    /// A part as it stands on the strip, from the left.
    struct Window: Equatable, Sendable { var from, to: CGFloat }

    /// Where the window stands on a strip `w` wide. It goes from edge to edge, whatever its width.
    func window(on w: CGFloat) -> Window {
        let span = end - start, wide = min(w, width(span, on: w))
        let from = length > span ? (w - wide) * start / (length - span) : 0
        return Window(from: from, to: from + wide)
    }

    /// Ten seconds of a long film would be no wider than a hair. So it is never narrower than something a
    /// finger can take, and a longer part is always seen to be longer.
    private func width(_ span: Double, on w: CGFloat) -> CGFloat { max(w * span / length, Self.narrowest + (span - 1) * Self.second) }

    /// How long a part of this width is.
    private func span(_ wide: CGFloat, on w: CGFloat) -> Double { min(wide * length / w, (wide - Self.narrowest) / Self.second + 1) }

    private static let narrowest: CGFloat = 28
    private static let second: CGFloat = 1.5

    /// The part when a finger has moved a grip of this one by `by` points, and where it is drawn while the
    /// finger holds it: the held edge under it, the other one where it was. Past a limit it stops, or
    /// pushes the other one along.
    func held(_ grip: Grip, by: CGFloat, on w: CGFloat) -> (part: ClipPart, window: Window) {
        var part = self
        let now = window(on: w), wide = now.to - now.from
        switch grip {
        case .whole:
            part.move(.whole, to: start + by * pace(on: w))
            let from = min(max(0, now.from + by), w - wide)
            return (part, Window(from: from, to: from + wide))
        case .start:
            let span = min(max(end - (end - Self.shortest).rounded(.down), span(wide - by, on: w)), end)
            part.move(.start, to: end - span)
            let from = max(0, now.to - width(span, on: w))
            return (part, Window(from: from, to: from + min(w, width(min(span, longest), on: w))))
        case .end:
            let span = min(max(Self.shortest, span(wide + by, on: w)), length - start)
            part.move(.end, to: start + span)
            let to = min(w, now.from + width(span, on: w))
            return (part, Window(from: to - min(w, width(min(span, longest), on: w)), to: to))
        }
    }

    /// The part with its middle brought to `x`, and where it is drawn while the finger is there.
    func brought(to x: CGFloat, on w: CGFloat) -> (part: ClipPart, window: Window) {
        let now = window(on: w), wide = now.to - now.from
        var part = self
        part.move(.whole, to: (x - wide / 2) * pace(on: w))
        let from = min(max(0, x - wide / 2), w - wide)
        return (part, Window(from: from, to: from + wide))
    }

    /// How many seconds one point of the strip is for the whole window.
    private func pace(on w: CGFloat) -> Double {
        let now = window(on: w), free = w - (now.to - now.from)
        return free > 0 ? (length - (end - start)) / free : 0
    }

    /// What a finger at `x` takes, when the part goes from `a` to `b`. The inside moves the part. A handle
    /// has 44 points from its inner edge outwards, and some of the inside only where as many are left there.
    /// nil: beside the part.
    static func grip(at x: CGFloat, _ a: CGFloat, _ b: CGFloat) -> Grip? {
        let inside = min(22, max(0, (b - a - 44) / 2))
        if x >= a - 44, x <= a + inside { return .start }
        if x <= b + 44, x >= b - inside { return .end }
        return x > a && x < b ? .whole : nil
    }
}

/// Pictures of a video for the picker: small ones over all of it, and a bigger one of the place that
/// is being chosen. The system reads them; what it can't read (MKV, WebM) has none.
@Observable
final class ClipFrames {
    private(set) var strip: [CGImage?] = []
    private(set) var still: CGImage?
    private(set) var readable: Bool

    @ObservationIgnored private let asset: AVURLAsset
    @ObservationIgnored private let length: Double
    @ObservationIgnored private var wanted: Double?
    @ObservationIgnored private var work: Task<Void, Never>?

    init(_ path: String, length: Double) {
        asset = AVURLAsset(url: URL(fileURLWithPath: path))
        self.length = length
        // Known by the name already: then nothing appears only to go away.
        readable = ["mp4", "m4v", "mov", "qt", "3gp", "3g2"].contains((path as NSString).pathExtension.lowercased())
    }

    /// The strip from left to right; it ends with the task it runs in.
    func read(_ count: Int, side: CGFloat) async {
        guard readable, strip.count != count else { return }
        strip = Array(repeating: nil, count: count)
        let step = length / Double(count)
        for n in 0..<count {
            let image = await Self.picture(asset, at: (Double(n) + 0.5) * step, near: step / 2, side: side)
            guard !Task.isCancelled, strip.count == count else { return }
            strip[n] = image
            // Three of them in vain: this one stays without pictures.
            if n == min(2, count - 1), strip.allSatisfy({ $0 == nil }) { return readable = false }
        }
    }

    /// The exact picture of a place. While one is being made only the last wish is remembered.
    func show(_ place: Double, side: CGFloat) {
        guard readable else { return }
        // After the last picture there is nothing.
        wanted = min(place, max(0, length - 0.1))
        guard work == nil else { return }
        work = Task { [weak self] in
            while !Task.isCancelled, let (asset, place) = self?.next() {
                var image = await Self.picture(asset, at: place, near: 0, side: side)
                if image == nil { image = await Self.picture(asset, at: place, near: 2, side: side) }
                guard !Task.isCancelled else { return }
                // Nothing there: the old one would be of another place.
                self?.still = image
            }
            self?.work = nil
        }
    }

    private func next() -> (AVURLAsset, Double)? {
        defer { wanted = nil }
        return wanted.map { (asset, $0) }
    }

    func close() {
        work?.cancel()
        work = nil
        wanted = nil
    }

    private nonisolated static func picture(_ asset: AVURLAsset, at place: Double, near: Double, side: CGFloat) async -> CGImage? {
        // The sound can go on without pictures: then the system may give the last one for any later place.
        if let track = try? await asset.loadTracks(withMediaType: .video).first, let its = try? await track.load(.timeRange), place > its.end.seconds + 1 { return nil }
        guard !Task.isCancelled else { return nil }
        // Only told to stop from elsewhere, which it allows at any time.
        nonisolated(unsafe) let maker = AVAssetImageGenerator(asset: asset)
        maker.appliesPreferredTrackTransform = true
        maker.maximumSize = CGSize(width: side, height: side)
        maker.requestedTimeToleranceBefore = CMTime(seconds: near, preferredTimescale: 600)
        maker.requestedTimeToleranceAfter = CMTime(seconds: near, preferredTimescale: 600)
        return await withTaskCancellationHandler {
            try? await maker.image(at: CMTime(seconds: place, preferredTimescale: 600)).image
        } onCancel: {
            maker.cancelAllCGImageGeneration()
        }
    }
}

/// From which part of a video the GIF will be: the picture of the chosen place, a strip of the video
/// with a window over it, and its times.
struct PartPicker: View {
    let file: MediaFile
    @Binding var part: ClipPart
    /// What was touched last: the steps move it, and its time has the accent.
    @State private var grip: ClipPart.Grip
    @State private var frames: ClipFrames
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.displayScale) private var scale

    init(file: MediaFile, part: Binding<ClipPart>) {
        self.file = file
        _part = part
        _grip = State(initialValue: part.wrappedValue.moves ? .whole : .start)
        _frames = State(initialValue: ClipFrames(file.path, length: part.wrappedValue.length))
    }

    private static let height: CGFloat = 204

    var body: some View {
        VStack(spacing: 8) {
            if frames.readable { still.transition(.opacity) }
            ClipStrip(frames: frames, part: $part, grip: $grip)
            times
        }
        .animation(Moves.change(calm), value: frames.readable)
        // Time in a video goes from the left everywhere.
        .environment(\.layoutDirection, .leftToRight)
        .onChange(of: part.place(grip), initial: true) { _, place in frames.show(place, side: Self.height * 1.8 * scale) }
        .onDisappear { frames.close() }
    }

    private var still: some View {
        let known = file.width.flatMap { w in file.height.map { CGFloat(w) / CGFloat(max(1, $0)) } } ?? 16 / 9
        let ratio = min(3, max(0.4, known))
        return ZStack {
            theme.well
            if let image = frames.still { Image(decorative: image, scale: 1).resizable().scaledToFit() }
        }
        .aspectRatio(ratio, contentMode: .fit)
        .clipShape(RoundedRectangle(cornerRadius: Look.inner, style: .continuous))
        // As wide as the strip, and never higher than this: an upright video stands in the middle.
        .frame(maxWidth: Self.height * ratio)
        .frame(maxWidth: .infinity)
        .accessibilityHidden(true)
    }

    // ----- the line under the strip

    private var times: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 4) {
                step("minus", -1)
                Spacer(minLength: 0)
                line.fixedSize()
                Spacer(minLength: 0)
                step("plus", 1)
            }
            // With large letters the steps go under it.
            VStack(spacing: 0) {
                line.lineLimit(1).minimumScaleFactor(0.5)
                HStack(spacing: 24) {
                    step("minus", -1)
                    step("plus", 1)
                }
            }
        }
    }

    private var line: some View {
        VStack(spacing: 0) {
            HStack(spacing: 5) {
                time(part.from, .start)
                Text("–")
                time(part.to, .end)
                Text("· \(part.span)")
            }
            .type(.label, digits: true)
            .foregroundStyle(theme.text2)
            // In the height the buttons have anyway.
            if part.isFull { Text(t("A GIF is a minute at most")).type(.caption).foregroundStyle(theme.text2).padding(.top, 1) }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(part.isFull ? Format.line(part.text, t("A GIF is a minute at most")) : part.text)
        .accessibilityIdentifier("gif.line")
    }

    private func time(_ text: String, _ which: ClipPart.Grip) -> some View {
        let on = grip == which || grip == .whole
        return Button { grip = which } label: {
            Text(text).fontWeight(.semibold).foregroundStyle(on ? theme.accent : theme.text)
                .contentShape(Rectangle().inset(by: -12))
        }
        .buttonStyle(PressStyle())
    }

    /// One second there or back; held it goes on.
    private func step(_ icon: String, _ by: Double) -> some View {
        Button { part.step(grip, by) } label: { IconPlate(icon: icon, size: 18) }
            .buttonStyle(PressStyle())
            .buttonRepeatBehavior(.enabled)
            .disabled(!part.can(grip, by))
            .accessibilityLabel(Format.line(grip == .end ? nil : t("Start of the part"), grip == .start ? nil : t("End of the part")) + (by < 0 ? " −" : " +") + t("{count} s", ["count": 1]))
            .accessibilityValue(part.text)
            .accessibilityIdentifier("gif.\(icon)")
    }
}

/// The video from its beginning to its end with a window over the part. Its two handles move by
/// themselves, the inside moves both, and a tap or a drag to the side beside it brings it there.
private struct ClipStrip: View {
    let frames: ClipFrames
    @Binding var part: ClipPart
    @Binding var grip: ClipPart.Grip
    @State private var hold: Hold?
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.displayScale) private var scale

    /// The finger that moves something here.
    private struct Hold: Equatable {
        /// nil: it came beside the window, whose middle then follows it.
        var grip: ClipPart.Grip?
        /// As it was when the finger came, so that a handle that was only pushed comes back with it.
        var part: ClipPart
        /// Where the window is drawn meanwhile.
        var window: ClipPart.Window
    }

    /// What the window moves with: a change of the width of the panel isn't among it.
    private struct Stand: Equatable {
        var part: ClipPart
        var window: ClipPart.Window?
    }

    private static let handle: CGFloat = 14
    private static let height: CGFloat = 52
    /// The margins of the panel belong to the outer handles.
    private static let beyond: CGFloat = 16

    var body: some View {
        GeometryReader { g in
            let w = max(1, g.size.width - 2 * Self.handle)
            let at = hold?.window ?? part.window(on: w), a = Self.handle + at.from, b = Self.handle + at.to
            ZStack(alignment: .topLeading) {
                // As wide as the picture above: at both ends it goes under the handle that stands there.
                film(g.size.width)
                // What stays out of the GIF steps back.
                if frames.readable {
                    theme.overlay.opacity(0.62).frame(width: max(0, a - Self.handle / 2))
                    theme.overlay.opacity(0.62).frame(width: max(0, g.size.width - b - Self.handle / 2)).offset(x: b + Self.handle / 2)
                } else {
                    // Without pictures there is nothing to fade: the part itself is coloured.
                    theme.selected.frame(width: max(0, b - a)).offset(x: a)
                }
                window(b - a).offset(x: a - Self.handle)
                spoken(.start, t("Start of the part"), part.from, "gif.start").offset(x: a - 34)
                spoken(.end, t("End of the part"), part.to, "gif.end").offset(x: b - 10)
            }
            // What a finger holds is where the finger is; everything else glides.
            .animation(hold?.grip == nil ? Moves.quick(calm) : nil, value: Stand(part: part, window: hold?.window))
            .overlay {
                StripTouches(tap: { tapped($0 - Self.beyond, w, a, b) }, drag: { dragged($0, w, a, b) })
                    .padding(.horizontal, -Self.beyond)
                    .accessibilityHidden(true)
            }
            .task(id: w > 440) { await frames.read(w > 440 ? 10 : 8, side: Self.height * 1.8 * scale) }
        }
        .frame(height: Self.height)
    }

    /// What is tapped is chosen; beside the window it comes there.
    private func tapped(_ x: CGFloat, _ w: CGFloat, _ a: CGFloat, _ b: CGFloat) {
        let what = ClipPart.grip(at: x, a, b)
        choose(what)
        if what == nil { part = part.brought(to: x - Self.handle, on: w).part }
    }

    /// All of a short video has nowhere to go: then a handle stays chosen, and the steps with it.
    private func choose(_ what: ClipPart.Grip?) { if part.moves || (what ?? .whole) != .whole { grip = what ?? .whole } }

    private func dragged(_ drag: StripTouches.Drag, _ w: CGFloat, _ a: CGFloat, _ b: CGFloat) {
        switch drag {
        case .began(let x):
            let what = ClipPart.grip(at: x - Self.beyond, a, b)
            choose(what)
            hold = Hold(grip: what, part: part, window: part.window(on: w))
        case .moved(let x, let by):
            guard let now = hold else { return }
            let new = now.grip.map { now.part.held($0, by: by, on: w) } ?? now.part.brought(to: x - Self.beyond - Self.handle, on: w)
            hold?.window = new.window
            if new.part != part { part = new.part }
        // Also when the system takes the finger away: it glides to its place.
        case .ended: hold = nil
        }
    }

    @ViewBuilder private func film(_ w: CGFloat) -> some View {
        let shape = RoundedRectangle(cornerRadius: 10, style: .continuous)
        if frames.readable, !frames.strip.isEmpty {
            HStack(spacing: 0) {
                ForEach(frames.strip.indices, id: \.self) { n in
                    theme.well
                        .overlay { if let image = frames.strip[n] { Image(decorative: image, scale: 1).resizable().scaledToFill().transition(.opacity) } }
                        .animation(.easeOut(duration: 0.15), value: frames.strip[n] == nil)
                        .clipped()
                }
            }
            .frame(width: w, height: Self.height)
            .clipShape(shape)
        } else {
            shape.fill(frames.readable ? theme.well : theme.track).frame(width: w, height: Self.height)
        }
    }

    private func window(_ inside: CGFloat) -> some View {
        let all = inside + 2 * Self.handle
        return WindowShape(side: Self.handle)
            .fill(theme.solid, style: FillStyle(eoFill: true))
            .overlay(alignment: .leading) { ridge }
            .overlay(alignment: .trailing) { ridge }
            .frame(width: all, height: Self.height)
    }

    private var ridge: some View { Capsule().fill(theme.onSolid.opacity(0.9)).frame(width: 3, height: 18).frame(width: Self.handle) }

    /// A handle for VoiceOver; the finger has the gesture over all of it.
    private func spoken(_ which: ClipPart.Grip, _ name: String, _ value: String, _ id: String) -> some View {
        Color.clear.frame(width: 44, height: Self.height)
            .accessibilityElement()
            .accessibilityLabel(name)
            .accessibilityValue(value)
            .accessibilityAdjustableAction { way in
                grip = which
                part.step(which, way == .increment ? 1 : -1)
            }
            .accessibilityIdentifier(id)
    }
}

/// The fingers on the strip. UIKit's recognisers, because only they can leave a finger that goes up or
/// down to the panel, which scrolls or closes with it.
private struct StripTouches: UIViewRepresentable {
    enum Drag {
        /// Where the finger came.
        case began(CGFloat)
        /// Where it is, and how far it has gone since it began to move something.
        case moved(CGFloat, by: CGFloat)
        case ended
    }

    var tap: (CGFloat) -> Void
    var drag: (Drag) -> Void

    func makeCoordinator() -> Hand { Hand(self) }

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.backgroundColor = .clear
        view.isAccessibilityElement = false
        let hand = context.coordinator
        let pan = UIPanGestureRecognizer(target: hand, action: #selector(Hand.dragged))
        pan.maximumNumberOfTouches = 1
        for r in [UITapGestureRecognizer(target: hand, action: #selector(Hand.tapped)), pan] as [UIGestureRecognizer] {
            r.delegate = hand
            view.addGestureRecognizer(r)
        }
        return view
    }

    func updateUIView(_: UIView, context: Context) { context.coordinator.touches = self }

    final class Hand: NSObject, UIGestureRecognizerDelegate {
        var touches: StripTouches
        /// Where the finger came. When the drag begins it is already some points further, over a narrow
        /// window even beside it.
        private var came: CGFloat?

        init(_ touches: StripTouches) { self.touches = touches }

        @objc func tapped(_ r: UITapGestureRecognizer) { touches.tap(r.location(in: r.view).x) }

        @objc func dragged(_ r: UIPanGestureRecognizer) {
            switch r.state {
            case .began:
                touches.drag(.began(came ?? r.location(in: r.view).x - r.translation(in: r.view).x))
                // What it took to know the way isn't jumped over.
                r.setTranslation(.zero, in: r.view)
            case .changed: touches.drag(.moved(r.location(in: r.view).x, by: r.translation(in: r.view).x))
            case .ended, .cancelled, .failed: touches.drag(.ended)
            default: break
            }
        }

        func gestureRecognizer(_ r: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            if r is UIPanGestureRecognizer, r.numberOfTouches == 0 { came = touch.location(in: r.view).x }
            return true
        }

        /// Only sideways; up and down belongs to the panel.
        func gestureRecognizerShouldBegin(_ r: UIGestureRecognizer) -> Bool {
            guard let pan = r as? UIPanGestureRecognizer else { return true }
            let (gone, speed) = (pan.translation(in: pan.view), pan.velocity(in: pan.view))
            return gone == .zero ? abs(speed.x) > abs(speed.y) : abs(gone.x) > abs(gone.y)
        }

        func gestureRecognizer(_: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith _: UIGestureRecognizer) -> Bool { false }

        /// The panel waits until it is clear which way the finger goes.
        func gestureRecognizer(_ r: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
            r is UIPanGestureRecognizer && other is UIPanGestureRecognizer
        }
    }
}

/// A frame with thick sides, open in the middle.
private nonisolated struct WindowShape: Shape {
    let side: CGFloat

    func path(in r: CGRect) -> Path {
        var p = Path(roundedRect: r, cornerRadius: 10, style: .continuous)
        let hole = r.insetBy(dx: side, dy: 3)
        if hole.width > 0 { p.addRoundedRect(in: hole, cornerSize: CGSize(width: min(3, hole.width / 2), height: 3)) }
        return p
    }
}
