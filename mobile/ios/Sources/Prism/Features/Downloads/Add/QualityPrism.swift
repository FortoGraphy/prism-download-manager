import PrismCore
import PrismShared
import SwiftUI

/// One of the choices the white light splits into.
nonisolated struct QualityRow: Identifiable, Equatable {
    var id: String
    /// "1080p60"
    var title: String
    /// "MP4 · HDR"
    var note: String
    /// "about 240 MB"
    var size: String
}

/// Choosing a quality: a beam from the prism to every choice, the picked one shines. Geometry and
/// widths are the design's.
struct QualityPrism: View {
    let title: String
    let rows: [QualityRow]
    let picked: String?
    let pick: (String) -> Void
    @State private var middles: [String: CGFloat] = [:]
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    private static let from: CGFloat = 52

    var body: some View {
        ZStack(alignment: .topLeading) {
            GeometryReader { g in
                let plan = HeroPlan(width: max(200, g.size.width), centre: CGPoint(x: 92, y: 42), size: 66)
                ZStack(alignment: .topLeading) {
                    ForEach(Array(rows.enumerated().reversed()), id: \.element.id) { i, r in
                        if let y = middles[r.id] { ray(plan, i, y, on: r.id == picked) }
                    }
                    PrismGlass(plan: plan, lit: true)
                }
            }
            .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 6) {
                Text(title).type(.headline).accessibilityAddTraits(.isHeader)
                    .padding(.leading, 150)
                    .frame(maxWidth: .infinity, minHeight: 92, alignment: .bottomLeading)
                    .padding(.bottom, 2)
                ForEach(Array(rows.enumerated()), id: \.element.id) { i, r in
                    row(i, r).onGeometryChange(for: CGFloat.self) { $0.frame(in: .named("quality")).midY } action: { middles[r.id] = $0 }
                }
            }
        }
        .coordinateSpace(.named("quality"))
    }

    private func color(_ i: Int) -> Color { rows.count <= 4 ? theme.ray(i) : theme.spectrum(i + 1) }

    private func ray(_ plan: HeroPlan, _ i: Int, _ y: CGFloat, on: Bool) -> some View {
        let n = CGFloat(max(1, rows.count - 1))
        let lane = Self.from - 20 - CGFloat(i) * min(9, 27 / n)
        let z = 0.2 + 0.51 * CGFloat(i) / n
        let start = CGPoint(x: plan.top.x + (plan.left.x - plan.top.x) * (0.92 - z), y: plan.top.y + (plan.left.y - plan.top.y) * (0.92 - z))
        let path = Path { p in
            p.move(to: start)
            p.addCurve(
                to: CGPoint(x: lane, y: plan.left.y + 22), control1: CGPoint(x: lane + 6, y: start.y + 6), control2: CGPoint(x: lane, y: start.y + 20)
            )
            p.addLine(to: CGPoint(x: lane, y: max(plan.left.y + 22, y - 11)))
            p.addQuadCurve(to: CGPoint(x: lane + 11, y: y), control: CGPoint(x: lane, y: y))
            p.addLine(to: CGPoint(x: Self.from - 4, y: y))
        }
        let width = 7 - 4.2 * CGFloat(i) / n
        return ZStack {
            if on, !theme.lightweight { path.stroke(color(i).opacity(0.28), style: StrokeStyle(lineWidth: 16, lineCap: .round)) }
            path.stroke(color(i), style: StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round))
        }
        .opacity(on ? 1 : 0.5)
        .animation(Moves.quick(calm), value: on)
    }

    private func row(_ i: Int, _ r: QualityRow) -> some View {
        let on = r.id == picked
        let shape = RoundedRectangle(cornerRadius: 15, style: .continuous)
        return Button { pick(r.id) } label: {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 0) {
                    Text(r.title).type(.strong)
                    if !r.note.isEmpty { Text(r.note).type(.caption).foregroundStyle(theme.text2) }
                }
                Spacer(minLength: 4)
                Text(r.size).type(.label, digits: true).foregroundStyle(on ? theme.text : theme.text2)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 6)
            .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
            .background(on ? color(i).opacity(0.15) : theme.control, in: shape)
            .overlay(shape.strokeBorder(on ? color(i).opacity(0.6) : theme.border, lineWidth: on ? 1.5 : 1))
            .contentShape(shape)
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .padding(.leading, Self.from)
        .accessibilityElement()
        .accessibilityLabel(Format.line(r.title, r.note.isEmpty ? nil : r.note, r.size.isEmpty ? nil : r.size))
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("quality.\(r.id)")
    }
}
