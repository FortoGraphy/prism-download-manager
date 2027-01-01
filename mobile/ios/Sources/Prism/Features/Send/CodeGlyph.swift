import SwiftUI

/// A small QR code as an icon: Prism's set has none.
struct CodeGlyph: View {
    var size = 21.0

    var body: some View {
        Canvas { c, s in
            let u = s.width / 21
            func box(_ x: Double, _ y: Double, _ w: Double, _ r: Double) -> Path { Path(roundedRect: CGRect(x: x * u, y: y * u, width: w * u, height: w * u), cornerRadius: r * u) }
            for (x, y) in [(1.0, 1.0), (12, 1), (1, 12)] {
                c.stroke(box(x + 0.75, y + 0.75, 6.5, 1.6), with: .foreground, lineWidth: 1.6 * u)
                c.fill(box(x + 3, y + 3, 2, 0.4), with: .foreground)
            }
            for (x, y) in [(12.0, 12.0), (17.4, 12), (14.7, 14.7), (12, 17.4), (17.4, 17.4)] { c.fill(box(x, y, 2.6, 0.7), with: .foreground) }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}
