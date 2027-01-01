import SwiftUI
import UIKit

/// An icon from Prism's own set, by its name on the desktop (`app/src/design/icons`) or in
/// `mobile/icons`. It takes the current foreground style.
public struct Icon: View {
    private let name: String
    private let size: CGFloat
    private let grows: Bool
    @ScaledMetric(relativeTo: .body) private var unit: CGFloat = 1

    /// `grows`: follows the text size (icons inside lines of text). Off in bars of a fixed height.
    public init(_ name: String, size: CGFloat = 22, grows: Bool = true) {
        self.name = name
        self.size = size
        self.grows = grows
    }

    public var body: some View {
        let side = size * (grows ? min(1.6, max(0.85, unit)) : 1)
        let glyph = Glyph.named(name)
        SwiftUI.Group {
            // Most are only lines: then it is one shape, not a stack of them.
            if let whole = glyph.whole {
                GlyphShape(path: whole).stroke(style: Self.pen(side / 24))
            } else {
                ZStack { ForEach(glyph.parts.indices, id: \.self) { i in Self.part(glyph.parts[i], side / 24) } }
            }
        }
        .frame(width: side, height: side)
        .accessibilityHidden(true)
    }

    private static func pen(_ k: CGFloat, _ dash: [CGFloat] = []) -> StrokeStyle {
        StrokeStyle(lineWidth: 1.75 * k, lineCap: .round, lineJoin: .round, dash: dash.map { $0 * k })
    }

    @ViewBuilder private static func part(_ part: Glyph.Part, _ k: CGFloat) -> some View {
        switch part.kind {
        case .fill: GlyphShape(path: part.path).fill()
        case .line(let dash): GlyphShape(path: part.path).stroke(style: pen(k, dash))
        }
    }
}

/// The lines of one icon on the 24 × 24 grid.
public struct Glyph: Sendable {
    enum Kind: Sendable {
        case fill
        case line(dash: [CGFloat])
    }

    struct Part: Sendable {
        var kind: Kind
        var path: Path
    }

    var parts: [Part]
    /// All of it as one path, when it is made of plain lines only.
    var whole: Path?

    public static func exists(_ name: String) -> Bool { IconData.paths[name] != nil }

    /// An unknown name shows the plain file icon, so a new icon in the core can't leave a hole.
    /// `tools/gen.py` fails the build before that happens.
    static func named(_ name: String) -> Glyph {
        cache.withLock { known in
            if let g = known[name] { return g }
            let g = Glyph(data: IconData.paths[name] ?? IconData.paths["file"] ?? "")
            known[name] = g
            return g
        }
    }

    private static let cache = Locked<[String: Glyph]>([:])
    private static let images = Locked<[String: UIImage]>([:])

    /// The icon as a picture that takes the colour of its place: for menus, swipe buttons and
    /// notifications, which can't draw an `Icon`.
    public static func image(_ name: String, side: CGFloat = 20) -> UIImage {
        let key = "\(name) \(side)"
        if let known = images.withLock({ $0[key] }) { return known }
        let k = side / 24
        let made = UIGraphicsImageRenderer(size: CGSize(width: side, height: side)).image { r in
            let c = r.cgContext
            c.setLineCap(.round)
            c.setLineJoin(.round)
            c.setLineWidth(1.75 * k)
            for part in named(name).parts {
                c.addPath(part.path.applying(CGAffineTransform(scaleX: k, y: k)).cgPath)
                switch part.kind {
                case .fill: c.fillPath()
                case .line(let dash):
                    c.setLineDash(phase: 0, lengths: dash.map { $0 * k })
                    c.strokePath()
                }
            }
        }.withRenderingMode(.alwaysTemplate)
        images.withLock { $0[key] = made }
        return made
    }

    /// See `icons()` in tools/gen.py for the format.
    init(data: String) {
        parts = data.split(separator: "|").map { text in
            switch text.first {
            case "f": return Part(kind: .fill, path: Path(ops: text.dropFirst()))
            case "d":
                let halves = text.dropFirst().split(separator: ":", maxSplits: 1)
                let dash = halves[0].split(separator: ",").compactMap { Double($0).map { CGFloat($0) } }
                return Part(kind: .line(dash: dash), path: Path(ops: halves.count > 1 ? halves[1] : ""))
            default: return Part(kind: .line(dash: []), path: Path(ops: text.dropFirst()))
            }
        }
        let plain = parts.allSatisfy { if case .line(let dash) = $0.kind { dash.isEmpty } else { false } }
        if plain, !parts.isEmpty { whole = parts.reduce(into: Path()) { $0.addPath($1.path) } }
    }
}

struct GlyphShape: Shape {
    let path: Path

    func path(in rect: CGRect) -> Path {
        path.applying(CGAffineTransform(translationX: rect.minX, y: rect.minY).scaledBy(x: rect.width / 24, y: rect.height / 24))
    }
}

extension Path {
    /// M, L, C and Z with absolute numbers, as `tools/gen.py` writes them.
    init(ops: Substring) {
        self.init()
        var numbers: [CGFloat] = []
        var command: Character = "Z"
        var word = ""

        func point(_ i: Int) -> CGPoint { CGPoint(x: numbers[i], y: numbers[i + 1]) }
        func finish(_ path: inout Path) {
            if !word.isEmpty, let v = Double(word) { numbers.append(CGFloat(v)) }
            word = ""
            switch command {
            case "M" where numbers.count == 2: path.move(to: point(0))
            case "L" where numbers.count == 2: path.addLine(to: point(0))
            case "C" where numbers.count == 6: path.addCurve(to: point(4), control1: point(0), control2: point(2))
            default: break
            }
            numbers.removeAll(keepingCapacity: true)
        }

        for ch in ops {
            switch ch {
            case "M", "L", "C", "Z":
                finish(&self)
                command = ch
                if ch == "Z" { closeSubpath() }
            case " ":
                if let v = Double(word) { numbers.append(CGFloat(v)) }
                word = ""
            default: word.append(ch)
            }
        }
        finish(&self)
    }
}
