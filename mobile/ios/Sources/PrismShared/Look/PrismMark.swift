import SwiftUI

/// The Prism logo, as `app/src/components/LogoMark.tsx` draws it.
public struct PrismMark: View {
    private let size: CGFloat
    /// White glass for dark places, indigo glass anywhere.
    private let white: Bool

    public init(size: CGFloat = 26, white: Bool = true) {
        self.size = size
        self.white = white
    }

    private static let prism = Path(ops: Substring(IconData.logoPrism))
    private static let rays = IconData.logoRays.map { ray in
        (color: RGBA(hex: ray.color) ?? .white, path: Path(ops: Substring(ray.path)), dash: ray.dash.map { CGFloat($0) })
    }

    public var body: some View {
        let k = size / 64
        ZStack {
            line([(1.5, 39.5), (10.6, 34.7)])
                .stroke(
                    LinearGradient(colors: [beam.opacity(0).color, beam.color], startPoint: at(1, 37), endPoint: at(11, 37)),
                    style: round(3.2 * k)
                )
            ForEach(Self.rays.indices, id: \.self) { i in
                let ray = Self.rays[i]
                Grid(path: ray.path).stroke(ray.color.color, style: StrokeStyle(lineWidth: 3.4 * k, lineCap: .round, dash: ray.dash.map { $0 * k }))
            }
            Grid(path: Self.prism).fill(gradient(glass, from: at(10, 8), to: at(46, 54)))
            Grid(path: Self.prism).stroke(gradient(rim, from: at(8, 8), to: at(48, 54)), style: StrokeStyle(lineWidth: 2 * k, lineJoin: .round))
            line([(11.5, 34.6), (41.2, 33.8)]).stroke(RGBA.white.opacity(white ? 0.55 : 0.7).color, style: round(2 * k))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private var beam: RGBA { white ? .white : RGBA(hex: "#8a8fa0")! }

    private var glass: [(RGBA, Double)] {
        white
            ? [(RGBA(1, 1, 1, 0.42), 0), (RGBA(1, 1, 1, 0.12), 0.55), (RGBA(1, 1, 1, 0.22), 1)]
            : [(RGBA(hex: "#a9a7ff")!.opacity(0.75), 0), (RGBA(hex: "#6461f2")!.opacity(0.35), 0.55), (RGBA(hex: "#4f4be0")!.opacity(0.55), 1)]
    }

    private var rim: [(RGBA, Double)] {
        white
            ? [(.white, 0), (RGBA(1, 1, 1, 0.45), 0.5), (RGBA(1, 1, 1, 0.8), 1)]
            : [(RGBA(hex: "#c9c8ff")!, 0), (RGBA(hex: "#6461f2")!, 0.5), (RGBA(hex: "#8e8cff")!, 1)]
    }

    private func gradient(_ stops: [(RGBA, Double)], from: UnitPoint, to: UnitPoint) -> LinearGradient {
        LinearGradient(stops: stops.map { .init(color: $0.0.color, location: $0.1) }, startPoint: from, endPoint: to)
    }

    private func at(_ x: Double, _ y: Double) -> UnitPoint { UnitPoint(x: x / 64, y: y / 64) }

    private func round(_ width: CGFloat) -> StrokeStyle { StrokeStyle(lineWidth: width, lineCap: .round) }

    private func line(_ points: [(Double, Double)]) -> Grid {
        Grid(path: Path { p in p.addLines(points.map { CGPoint(x: $0.0, y: $0.1) }) })
    }

    private struct Grid: Shape {
        let path: Path

        func path(in rect: CGRect) -> Path { path.applying(CGAffineTransform(scaleX: rect.width / 64, y: rect.height / 64)) }
    }
}
