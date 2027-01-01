import PrismCore
import PrismShared
import SwiftUI

/// A group of things on its own surface.
struct Card<Content: View>: View {
    var padding: CGFloat = 16
    @ViewBuilder let content: Content
    @Environment(\.theme) private var theme

    var body: some View {
        content
            .surface(.card)
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .cardPlate()
    }
}

extension View {
    /// The surface of a card, for one laid out in another way (a tile, a card that can be tapped).
    func cardPlate(radius: CGFloat = Look.card) -> some View { modifier(CardPlate(radius: radius)) }
}

private struct CardPlate: ViewModifier {
    let radius: CGFloat
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content.measured()
            .background(theme.raised.opacity(theme.dark ? 0.82 : 0.9), in: shape)
            .overlay { shape.strokeBorder(theme.dark ? theme.border : theme.borderSubtle, lineWidth: 1).allowsHitTesting(false) }
    }
}

/// One row of a card that is made of rows of a list: only the ends of the card are round, and a thin
/// line parts the rows. `on`: the row is picked, or has just come.
struct CardRow: ViewModifier {
    let first, last: Bool
    var on = false
    /// Where the line begins: under the text of the row.
    var line: CGFloat = 70
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        let r = Look.card
        // All of it behind the row, as shapes: they are as large as the row, and nothing is measured.
        content.background {
            ZStack {
                UnevenRoundedRectangle(topLeadingRadius: first ? r : 0, bottomLeadingRadius: last ? r : 0, bottomTrailingRadius: last ? r : 0, topTrailingRadius: first ? r : 0, style: .continuous)
                    .fill(theme.raised.opacity(theme.dark ? 0.82 : 0.9))
                if !last { Divide(from: line, to: 14).fill(theme.divider) }
                if on { RoundedRectangle(cornerRadius: r - 6, style: .continuous).inset(by: 4).fill(theme.selected) }
                Edge(first: first, last: last, radius: r - 0.5).stroke(theme.dark ? theme.border : theme.borderSubtle, lineWidth: 1)
            }
        }
    }

    /// The thin line at the end of the row, from where its text begins.
    private nonisolated struct Divide: Shape {
        let from, to: CGFloat
        func path(in rect: CGRect) -> Path { Path(CGRect(x: rect.minX + from, y: rect.maxY - 1, width: max(0, rect.width - from - to), height: 1)) }
    }

    private nonisolated struct Edge: Shape {
        let first, last: Bool
        let radius: CGFloat

        func path(in rect: CGRect) -> Path {
            let b = rect.insetBy(dx: 0.5, dy: 0), r = radius
            let top = b.minY + 0.5, end = b.maxY - 0.5
            return Path { p in
                if last {
                    p.move(to: CGPoint(x: b.midX, y: end))
                    p.addArc(tangent1End: CGPoint(x: b.minX, y: end), tangent2End: CGPoint(x: b.minX, y: top), radius: r)
                } else {
                    p.move(to: CGPoint(x: b.minX, y: b.maxY))
                }
                if first {
                    p.addArc(tangent1End: CGPoint(x: b.minX, y: top), tangent2End: CGPoint(x: b.maxX, y: top), radius: r)
                    p.addArc(tangent1End: CGPoint(x: b.maxX, y: top), tangent2End: CGPoint(x: b.maxX, y: end), radius: r)
                } else {
                    p.addLine(to: CGPoint(x: b.minX, y: b.minY))
                    p.move(to: CGPoint(x: b.maxX, y: b.minY))
                }
                if last {
                    p.addArc(tangent1End: CGPoint(x: b.maxX, y: end), tangent2End: CGPoint(x: b.midX, y: end), radius: r)
                    p.addLine(to: CGPoint(x: b.midX, y: end))
                } else {
                    p.addLine(to: CGPoint(x: b.maxX, y: b.maxY))
                }
            }
        }
    }
}

/// The name above a part of a screen, with an optional button at the right.
struct SectionHeader<Trailing: View>: View {
    let title: String
    @ViewBuilder let trailing: Trailing

    init(_ title: String, @ViewBuilder trailing: () -> Trailing) {
        self.title = title
        self.trailing = trailing()
    }

    var body: some View {
        HStack(spacing: 12) {
            // Never bigger than the name of the screen.
            Text(title).type(.headline, top: 30).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            trailing
        }
        .frame(minHeight: 24)
        .padding(.top, Look.group)
        .padding(.bottom, Look.name)
    }
}

extension SectionHeader where Trailing == EmptyView {
    init(_ title: String) { self.init(title) { EmptyView() } }
}

/// The name of a screen with its buttons. In `Screen` and `.pinnedHeader` it stays at the top: its
/// buttons float over the content and the name gets smaller when the content goes under it.
struct ScreenHeader<Trailing: View>: View {
    let title: String
    var back: (() -> Void)?
    /// Of a page over another one: it stands beside the way back.
    var small = false
    @ViewBuilder let trailing: Trailing

    // `trailing` has no default: with one, Swift 6 gives a closure after the brackets to `back`.
    init(_ title: String, back: (() -> Void)? = nil, small: Bool = false, @ViewBuilder trailing: () -> Trailing) {
        self.title = title
        self.back = back
        self.small = small
        self.trailing = trailing()
    }

    init(_ title: String, back: (() -> Void)? = nil) where Trailing == EmptyView {
        self.init(title, back: back) { EmptyView() }
    }

    @Environment(\.headerFold) private var fold

    var body: some View {
        HStack(spacing: 10) {
            if let back { IconButton("chevron-left", t("Back")) { back() } }
            // One word gets smaller; on two lines it would be broken in the middle.
            Text(title).type(small ? .title2 : .title, top: small ? 34 : nil).lineLimit(title.contains(" ") ? 2 : 1).minimumScaleFactor(0.6).accessibilityAddTraits(.isHeader)
                .scaleEffect(small ? 1 : 1 - 0.3 * fold, anchor: .leading)
            Spacer(minLength: 0)
            GlassGroup { HStack(spacing: 8) { trailing } }
        }
        .frame(minHeight: 44)
    }
}

/// A line of a list: a picture or an icon, a name, a second line and something at the end.
struct ListRow<Leading: View, Trailing: View>: View {
    let title: String
    var detail: String?
    var detailColor: Color?
    var titleLines: Int
    /// nil: the row itself does nothing.
    var action: (() -> Void)?
    @ViewBuilder let leading: Leading
    @ViewBuilder let trailing: Trailing

    init(
        _ title: String, detail: String? = nil, detailColor: Color? = nil, titleLines: Int = 2, action: (() -> Void)? = nil,
        @ViewBuilder leading: () -> Leading, @ViewBuilder trailing: () -> Trailing
    ) {
        self.title = title
        self.detail = detail
        self.detailColor = detailColor
        self.titleLines = titleLines
        self.action = action
        self.leading = leading()
        self.trailing = trailing()
    }

    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 12) {
            if let action {
                Button(action: action) { texts }.buttonStyle(PressStyle(scale: 0.99))
            } else {
                texts
            }
            trailing
        }
        .frame(minHeight: Look.row)
    }

    private var texts: some View {
        HStack(spacing: 12) {
            leading
            VStack(alignment: .leading, spacing: 2) {
                Text(title).type(.strong).lineLimit(titleLines).truncationMode(.middle)
                if let detail, !detail.isEmpty {
                    Text(detail).type(.caption, digits: true).foregroundStyle(detailColor ?? theme.text2).lineLimit(3)
                }
            }
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, 8)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

extension ListRow where Leading == IconTile {
    init(
        _ title: String, detail: String? = nil, icon: String, tint: Color? = nil, action: (() -> Void)? = nil,
        @ViewBuilder trailing: () -> Trailing
    ) {
        self.init(title, detail: detail, action: action, leading: { IconTile(icon, tint: tint) }, trailing: trailing)
    }
}

extension ListRow where Leading == IconTile, Trailing == Chevron {
    /// A row that leads somewhere.
    init(_ title: String, detail: String? = nil, icon: String, tint: Color? = nil, action: @escaping () -> Void) {
        self.init(title, detail: detail, icon: icon, tint: tint, action: action) { Chevron() }
    }
}

struct Chevron: View {
    @Environment(\.theme) private var theme
    var body: some View { Icon("chevron-right", size: 18).foregroundStyle(theme.text3).flipsForRightToLeftLayoutDirection(true) }
}

/// An icon on a soft square of its colour.
struct IconTile: View {
    let icon: String
    var tint: Color?
    var side: CGFloat

    init(_ icon: String, tint: Color? = nil, side: CGFloat = Look.tile) {
        self.icon = icon
        self.tint = tint
        self.side = side
    }

    @Environment(\.theme) private var theme

    var body: some View {
        let color = tint ?? theme.accent
        let shape = RoundedRectangle(cornerRadius: side * 0.28, style: .continuous)
        Icon(icon, size: side * 0.5, grows: false)
            .foregroundStyle(color)
            .frame(width: side, height: side)
            .background(color.opacity(theme.dark ? 0.17 : 0.13), in: shape)
            .overlay(shape.strokeBorder(color.opacity(theme.dark ? 0.2 : 0.14), lineWidth: 1))
    }
}

/// The thin line between rows.
struct Hairline: View {
    @Environment(\.theme) private var theme
    var body: some View { Rectangle().fill(theme.divider).frame(height: 1).accessibilityHidden(true) }
}

/// The line between rows of a card. It begins where the text begins: `from` 52 after an icon tile,
/// 0 when the row has no icon. The card's own margin ends it.
struct InsetLine: View {
    var from: CGFloat = Look.tile + 12
    var body: some View { Hairline().padding(.leading, from) }
}

/// The state of a download: its icon and name in its colour.
struct StatusLabel: View {
    let look: StatusLook
    var digits = false
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 6) {
            Icon(look.icon, size: 16)
            Text(look.title).type(.caption, digits: digits)
        }
        .foregroundStyle(theme.tone(look.tone))
        .accessibilityElement(children: .combine)
    }
}

/// How far something is, as the end of a beam. Without a size a light runs through it.
struct ProgressBeam: View {
    /// 0…1; nil = not known.
    let fraction: Double?
    var color: Color?
    var height: CGFloat = 5
    var active = true

    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.isShown) private var shown

    var body: some View {
        let color = color ?? theme.accent
        SwiftUI.Group {
            if let fraction {
                // Two shapes: a new value only draws the second one again.
                Capsule().fill(theme.track).overlay { Reach(fraction: fraction).fill(color) }
            } else if active {
                waiting(color)
            } else {
                Capsule().fill(theme.track)
            }
        }
        .frame(height: height)
        .accessibilityElement()
        .accessibilityLabel(t("Progress"))
        .accessibilityValue(fraction.map { Format.percent($0) } ?? t("Working"))
    }

    /// From the beginning of the bar as far as it is.
    private nonisolated struct Reach: Shape {
        let fraction: Double
        func path(in rect: CGRect) -> Path {
            guard fraction > 0 else { return Path() }
            let width = max(rect.height, rect.width * min(1, fraction))
            return Path(roundedRect: CGRect(x: rect.minX, y: rect.minY, width: width, height: rect.height), cornerRadius: rect.height / 2)
        }
    }

    /// A light runs through it, or it is lit as a whole.
    private func waiting(_ color: Color) -> some View {
        GeometryReader { g in
            ZStack(alignment: .leading) {
                Capsule().fill(theme.track)
                let still = calm || !shown || !Stir.shared.awake
                // It stops and goes on, and never leaves: see BeamFlow.
                TimelineView(.animation(minimumInterval: 1 / 20, paused: still)) { time in
                    let part = g.size.width * 0.35
                    let at = time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1.4) / 1.4
                    Capsule().fill(still ? color.opacity(0.45) : color).frame(width: still ? g.size.width : part)
                        .offset(x: still ? 0 : -part + (g.size.width + part) * at)
                }
            }
            .clipShape(Capsule())
        }
    }
}
