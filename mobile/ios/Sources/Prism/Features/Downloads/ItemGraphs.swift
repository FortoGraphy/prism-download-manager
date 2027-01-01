import PrismCore
import PrismShared
import SwiftUI

/// The speed over the last minute, from left to right.
struct SpeedGraph: View {
    /// Two samples a second, oldest first.
    let samples: [UInt64]
    @Environment(\.theme) private var theme

    nonisolated static let seconds = 60

    var body: some View {
        let shown = Array(samples.suffix(Self.seconds * 2))
        let peak = shown.max() ?? 0
        let running = shown.filter { $0 > 0 }
        let average = running.isEmpty ? 0 : running.reduce(0, +) / UInt64(running.count)
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 14) {
                Text(t("Speed")).type(.strong)
                Spacer(minLength: 0)
                Text("\(t("Average")) \(Format.speed(average))").type(.caption, digits: true).foregroundStyle(theme.text2)
                Text("\(t("Peak")) \(Format.speed(peak))").type(.caption, digits: true).foregroundStyle(theme.text2)
            }
            .lineLimit(1)
            .minimumScaleFactor(0.7)
            Canvas { c, size in
                for i in 1...2 {
                    let y = size.height * CGFloat(i) / 3
                    c.stroke(Path { $0.move(to: CGPoint(x: 0, y: y)); $0.addLine(to: CGPoint(x: size.width, y: y)) }, with: .color(theme.border), lineWidth: 1)
                }
                guard shown.count > 1, peak > 0 else { return }
                let step = size.width / CGFloat(Self.seconds * 2 - 1)
                let top = CGFloat(peak) * 1.12
                func at(_ i: Int) -> CGPoint {
                    CGPoint(x: size.width - CGFloat(shown.count - 1 - i) * step, y: size.height - 1 - CGFloat(shown[i]) / top * (size.height - 2))
                }
                var line = Path()
                line.move(to: at(0))
                for i in 1..<shown.count {
                    // Through the middles, so the line has no corners.
                    let (a, b) = (at(i - 1), at(i))
                    line.addQuadCurve(to: CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2), control: a)
                }
                line.addLine(to: at(shown.count - 1))
                var area = line
                area.addLine(to: CGPoint(x: size.width, y: size.height))
                area.addLine(to: CGPoint(x: at(0).x, y: size.height))
                area.closeSubpath()
                c.fill(area, with: .linearGradient(
                    Gradient(colors: [theme.accent.opacity(0.32), theme.accent.opacity(0.02)]), startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)
                ))
                c.stroke(line, with: .color(theme.accent), style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
            }
            .frame(height: 84)
        }
        .accessibilityElement()
        .accessibilityLabel("\(t("Speed")): \(Format.speed(shown.last ?? 0)), \(t("Average")) \(Format.speed(average)), \(t("Peak")) \(Format.speed(peak))")
    }
}

/// Which parts of the file are here: every connection has its colour of the spectrum.
struct FileMap: View {
    /// 0…1 of the file: from, to, and which connection wrote it (nil: nobody now).
    struct Run: Equatable {
        var from: Double
        var to: Double
        var of: Int?
        var share: Double = 1
    }

    let runs: [Run]
    var height: CGFloat = 12
    @Environment(\.theme) private var theme

    var body: some View {
        Canvas { c, size in
            let shape = Path(roundedRect: CGRect(origin: .zero, size: size), cornerRadius: size.height / 2)
            c.fill(shape, with: .color(theme.track))
            c.clip(to: shape)
            for r in runs where r.to > r.from && r.share > 0 {
                let x = r.from * size.width
                let rect = CGRect(x: x, y: 0, width: max(1, (r.to - r.from) * size.width), height: size.height)
                c.fill(Path(rect), with: .color((r.of.map { theme.spectrum($0) } ?? theme.accent).opacity(0.25 + 0.75 * r.share)))
            }
        }
        .frame(height: height)
        .accessibilityHidden(true)
    }

    static func of(_ d: Details) -> [Run] {
        if !d.pieces.isEmpty {
            let n = Double(d.pieces.count)
            return d.pieces.enumerated().map { Run(from: Double($0) / n, to: Double($0 + 1) / n, of: nil, share: Double($1)) }
        }
        guard let end = d.segments.map(\.end).max(), end > 0 else { return [] }
        return d.segments.sorted { $0.start < $1.start }.enumerated().map {
            Run(from: Double($1.start) / Double(end), to: Double($1.pos) / Double(end), of: $0)
        }
    }
}
