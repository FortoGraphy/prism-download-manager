import PrismShared
import SwiftUI

/// Sharing into Prism as it goes on this system: a page with its Share button, the system's sheet
/// with Prism in it, and the card that says it was added. Without movement the sheet stands still.
struct ShareDemo: View {
    private enum Step: Int { case page, press, sheet, pick, added }

    @State private var step = Step.page
    @State private var filled = false
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        let frame = RoundedRectangle(cornerRadius: 30, style: .continuous)
        ZStack(alignment: .bottom) {
            page
            Color.black.opacity(step == .sheet || step == .pick ? 0.4 : 0)
            sheet.offset(y: step == .sheet || step == .pick ? 0 : 190)
            added.offset(y: step == .added ? 0 : 110)
        }
        .frame(maxWidth: 300)
        .frame(height: 280)
        .background(theme.base)
        .clipShape(frame)
        .overlay(frame.strokeBorder(theme.borderStrong, lineWidth: 1))
        // A picture of a phone: its words don't grow with the text size.
        .dynamicTypeSize(...DynamicTypeSize.large)
        .accessibilityHidden(true)
        .task(id: calm) { await play() }
    }

    private func play() async {
        if calm { return step = .sheet }
        while !Task.isCancelled {
            filled = false
            for (next, wait) in [(Step.page, 900), (.press, 350), (.sheet, 1300), (.pick, 450), (.added, 300)] {
                withAnimation(.spring(duration: 0.4, bounce: 0)) { step = next }
                try? await Task.sleep(for: .milliseconds(wait))
                if Task.isCancelled { return }
            }
            withAnimation(.linear(duration: 1.8)) { filled = true }
            try? await Task.sleep(for: .milliseconds(2400))
        }
    }

    private func line(_ width: CGFloat, _ height: CGFloat = 9) -> some View { Capsule().fill(theme.track).frame(width: width, height: height) }

    /// Where the finger presses.
    private func touch(_ on: Bool) -> some View {
        Circle().fill(theme.text.opacity(on ? 0.28 : 0)).frame(width: 46, height: 46).scaleEffect(on ? 0.95 : 1.4)
    }

    private var page: some View {
        VStack(alignment: .leading, spacing: 11) {
            HStack(spacing: 10) {
                Circle().fill(theme.track).frame(width: 30, height: 30)
                VStack(alignment: .leading, spacing: 6) {
                    line(110)
                    line(70, 7)
                }
                Spacer(minLength: 0)
                ShareSign().stroke(theme.accent, style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round)).frame(width: 15, height: 20).offset(y: -1.5).frame(width: 40, height: 40)
                    .background(theme.control, in: Circle()).overlay(Circle().strokeBorder(theme.borderStrong, lineWidth: 1))
                    .overlay { touch(step == .press) }
            }
            RoundedRectangle(cornerRadius: 16, style: .continuous).fill(theme.track).frame(height: 112).overlay { Icon("play", size: 34, grows: false).foregroundStyle(theme.text3) }
            line(230)
            line(190)
            line(210)
            Spacer(minLength: 0)
        }
        .padding(18)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private var sheet: some View {
        let shape = UnevenRoundedRectangle(topLeadingRadius: 26, topTrailingRadius: 26, style: .continuous)
        return VStack(alignment: .leading, spacing: 14) {
            Text(t("Share")).type(.strong)
            HStack(spacing: 0) {
                other
                Spacer(minLength: 0)
                VStack(spacing: 7) {
                    PrismMark(size: 34).frame(width: 52, height: 52).background(Color(red: 0.05, green: 0.055, blue: 0.08), in: RoundedRectangle(cornerRadius: 13, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(theme.accent.opacity(step == .sheet || step == .pick ? 1 : 0), lineWidth: 2))
                        .scaleEffect(step == .pick ? 0.94 : step == .sheet ? 1.06 : 1)
                        .overlay { touch(step == .pick) }
                    Text("Prism").type(.tiny)
                }
                Spacer(minLength: 0)
                other
                Spacer(minLength: 0)
                other
            }
        }
        .padding(18)
        .frame(maxWidth: .infinity)
        .background(theme.overlay, in: shape)
        .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
    }

    private var other: some View {
        VStack(spacing: 11) {
            RoundedRectangle(cornerRadius: 13, style: .continuous).fill(theme.track).frame(width: 52, height: 52)
            line(34, 7)
        }
    }

    private var added: some View {
        let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
        return HStack(spacing: 12) {
            IconTile("status-downloading", side: 38)
            VStack(alignment: .leading, spacing: 8) {
                Text(t("Added to downloads")).type(.label).fontWeight(.semibold)
                GeometryReader { g in
                    Capsule().fill(theme.track)
                        .overlay(alignment: .leading) { Capsule().fill(theme.accent).frame(width: g.size.width * (filled ? 1 : 0.04)) }
                }
                .frame(height: 5)
            }
        }
        .padding(14)
        .background(theme.overlay, in: shape)
        .overlay(shape.strokeBorder(theme.accent.opacity(0.45), lineWidth: 1))
        .padding(12)
    }
}

/// The sign apps of the system have on their Share button: a box with an arrow out of it.
nonisolated private struct ShareSign: Shape {
    func path(in r: CGRect) -> Path {
        Path { p in
            let top = r.minY + r.height * 0.36
            p.move(to: CGPoint(x: r.minX + r.width * 0.3, y: top))
            p.addLine(to: CGPoint(x: r.minX, y: top))
            p.addLine(to: CGPoint(x: r.minX, y: r.maxY))
            p.addLine(to: CGPoint(x: r.maxX, y: r.maxY))
            p.addLine(to: CGPoint(x: r.maxX, y: top))
            p.addLine(to: CGPoint(x: r.minX + r.width * 0.7, y: top))
            p.move(to: CGPoint(x: r.midX, y: r.minY + r.height * 0.66))
            p.addLine(to: CGPoint(x: r.midX, y: r.minY))
            p.move(to: CGPoint(x: r.midX - r.width * 0.26, y: r.minY + r.height * 0.2))
            p.addLine(to: CGPoint(x: r.midX, y: r.minY))
            p.addLine(to: CGPoint(x: r.midX + r.width * 0.26, y: r.minY + r.height * 0.2))
        }
    }
}
