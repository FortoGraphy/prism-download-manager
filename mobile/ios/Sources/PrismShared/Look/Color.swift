import SwiftUI

/// A plain sRGB colour that can be mixed, compared and sent to the widget.
public struct RGBA: Equatable, Hashable, Sendable {
    public var r, g, b, a: Double

    public init(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) {
        self.r = r
        self.g = g
        self.b = b
        self.a = a
    }

    /// `#abc`, `abc`, `#aabbcc` or `aabbcc`; anything else is nil.
    public init?(hex: String) {
        var h = hex.trimmingCharacters(in: .whitespaces)
        if h.hasPrefix("#") { h.removeFirst() }
        if h.count == 3 { h = h.map { "\($0)\($0)" }.joined() }
        guard h.count == 6, h.allSatisfy(\.isHexDigit), let v = UInt32(h, radix: 16) else { return nil }
        self.init(Double(v >> 16 & 255) / 255, Double(v >> 8 & 255) / 255, Double(v & 255) / 255)
    }

    public var hex: String {
        func part(_ v: Double) -> String {
            let s = String(Int((min(1, max(0, v)) * 255).rounded()), radix: 16)
            return s.count == 1 ? "0" + s : s
        }
        return "#" + part(r) + part(g) + part(b)
    }

    public var color: Color { Color(.sRGB, red: r, green: g, blue: b, opacity: a) }

    public func opacity(_ o: Double) -> RGBA { RGBA(r, g, b, a * o) }

    /// `t` = how much of the other colour.
    public func mixed(with o: RGBA, _ t: Double) -> RGBA {
        RGBA(r + (o.r - r) * t, g + (o.g - g) * t, b + (o.b - b) * t, a + (o.a - a) * t)
    }

    /// This colour laid over an opaque one.
    public func over(_ back: RGBA) -> RGBA {
        RGBA(back.r + (r - back.r) * a, back.g + (g - back.g) * a, back.b + (b - back.b) * a)
    }

    /// WCAG relative luminance.
    var luminance: Double {
        func part(_ c: Double) -> Double { c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
        return 0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
    }

    /// WCAG contrast ratio, 1–21.
    public func contrast(_ o: RGBA) -> Double {
        let (x, y) = (max(luminance, o.luminance), min(luminance, o.luminance))
        return (x + 0.05) / (y + 0.05)
    }

    public static let white = RGBA(1, 1, 1)
    public static let black = RGBA(0, 0, 0)
    /// Dark text on bright fills.
    public static let ink = RGBA(17 / 255, 19 / 255, 24 / 255)
}

/// The accent of one theme: the same roles as the accent variables in tokens.css.
public struct AccentColors: Equatable, Sendable {
    /// Text and icons in the accent.
    public var text: RGBA
    /// Soft washes behind selected things.
    public var tint: RGBA
    /// Fills: main buttons, switches.
    public var solid: RGBA
    /// Text on `solid`.
    public var onSolid: RGBA
    /// The other end of gradients.
    public var second: RGBA

    /// Names of the presets, in the order of Settings.
    public static let presets = ["prism", "cyan", "emerald", "amber", "rose", "graphite"]

    public static func named(_ name: String, custom: String = "", dark: Bool) -> AccentColors {
        if name == "custom", let c = RGBA(hex: custom) { return own(c, dark: dark) }
        let pair = all[name] ?? all["prism"]!
        return dark ? pair.dark : pair.light
    }

    /// The accent made from one picked colour, as `accentVars` in app/src/lib/color.ts does it:
    /// text at least 4.5 : 1 on the theme's surfaces, fills at least 2 : 1.
    static func own(_ base: RGBA, dark: Bool) -> AccentColors {
        let raised = dark ? RGBA(hex: "#14151c")! : .white
        let surface = RGBA(hex: dark ? "#0d0e13" : "#fbfbfd")!
        let text = HSL(base).readable(on: raised, 4.5, lighter: dark) ?? base
        let solid = HSL(base).readable(on: surface, 2, lighter: dark) ?? base
        return AccentColors(
            text: text,
            tint: dark ? solid.mixed(with: text, 0.5) : solid,
            solid: solid,
            onSolid: solid.contrast(.white) >= solid.contrast(.ink) ? .white : .ink,
            second: HSL(solid).turned(by: -35).rgb
        )
    }
}

/// Hue 0–360, the rest 0–1.
struct HSL {
    var h, s, l: Double
    private let original: RGBA

    init(_ c: RGBA) {
        original = c
        let mx = max(c.r, c.g, c.b), mn = min(c.r, c.g, c.b), d = mx - mn
        l = (mx + mn) / 2
        s = d == 0 ? 0 : d / (1 - abs(2 * l - 1))
        var hue = 0.0
        if d > 0 {
            if mx == c.r {
                hue = ((c.g - c.b) / d).truncatingRemainder(dividingBy: 6)
            } else if mx == c.g {
                hue = (c.b - c.r) / d + 2
            } else {
                hue = (c.r - c.g) / d + 4
            }
        }
        h = (hue * 60 + 360).truncatingRemainder(dividingBy: 360)
    }

    var rgb: RGBA {
        let a = s * min(l, 1 - l)
        func f(_ n: Double) -> Double {
            let k = (n + h / 30).truncatingRemainder(dividingBy: 12)
            return l - a * max(-1, min(k - 3, 9 - k, 1))
        }
        return RGBA(f(0), f(8), f(4))
    }

    func turned(by degrees: Double) -> HSL {
        var c = self
        c.h = (h + degrees + 360).truncatingRemainder(dividingBy: 360)
        return c
    }

    /// Lighter or darker in small steps until it has the contrast; nil when it already has it.
    func readable(on back: RGBA, _ least: Double, lighter: Bool) -> RGBA? {
        if original.contrast(back) >= least { return nil }
        var c = self
        while lighter ? c.l <= 1 : c.l >= 0 {
            let rgb = c.rgb
            if rgb.contrast(back) >= least { return rgb }
            c.l += lighter ? 0.01 : -0.01
        }
        return lighter ? .white : .black
    }
}
