import SwiftUI

/// What a state is about; the colour follows the theme.
public enum Tone: String, Codable, Sendable {
    case accent, success, warning, danger, info, neutral
}

/// Colours and materials for everything on the screen. Read it with `@Environment(\.theme)`:
/// `theme.text2`, `theme.raised`, `theme.accent`, `theme.ray(0)`.
///
/// It is one reference: every view keeps a copy of it, and with the colours themselves in it (2 KB)
/// a page of the player filled the whole stack of an iPhone's main thread and the app ended.
@dynamicMemberLookup
public struct Theme: Equatable, Sendable {
    private struct Values: Equatable, Sendable {
        var dark: Bool
        var palette: Palette
        var accents: AccentColors
        var accentsOnDark: AccentColors
        var glass: Bool
        var lightweight: Bool
        var scale: Double
    }

    private final class Box: Sendable {
        let values: Values
        init(_ values: Values) { self.values = values }
    }

    private var box: Box

    public var dark: Bool { get { box.values.dark } set { change { $0.dark = newValue } } }
    public var palette: Palette { get { box.values.palette } set { change { $0.palette = newValue } } }
    public var accents: AccentColors { get { box.values.accents } set { change { $0.accents = newValue } } }
    /// The same accent for things that are dark in both themes (messages, the player).
    public var accentsOnDark: AccentColors { get { box.values.accentsOnDark } set { change { $0.accentsOnDark = newValue } } }
    /// Translucent bars ("Liquid glass"). Never in Lightweight mode.
    public var glass: Bool { get { box.values.glass } set { change { $0.glass = newValue } } }
    /// Lightweight mode: no shadows either.
    public var lightweight: Bool { get { box.values.lightweight } set { change { $0.lightweight = newValue } } }
    /// Prism's own text size, on top of the system's.
    public var scale: Double { get { box.values.scale } set { change { $0.scale = newValue } } }

    public init(
        dark: Bool, accent: String = "prism", customAccent: String = "", glass: Bool = true,
        lightweight: Bool = false, scale: Double = 1, moreContrast: Bool = false
    ) {
        let accents = AccentColors.named(accent, custom: customAccent, dark: dark)
        var v = Values(
            dark: dark, palette: dark ? .dark : .light, accents: accents,
            accentsOnDark: dark ? accents : .named(accent, custom: customAccent, dark: true),
            glass: glass && !lightweight, lightweight: lightweight, scale: scale
        )
        if moreContrast {
            v.palette.text2 = v.palette.text
            v.palette.text3 = v.palette.text2
            v.palette.borderSubtle = v.palette.border
            v.palette.border = v.palette.borderStrong
            v.glass = false
        }
        box = Box(v)
    }

    private mutating func change(_ how: (inout Values) -> Void) {
        var v = box.values
        how(&v)
        box = Box(v)
    }

    public static func == (a: Theme, b: Theme) -> Bool { a.box === b.box || a.box.values == b.box.values }

    public subscript(dynamicMember part: KeyPath<Palette, RGBA>) -> Color { palette[keyPath: part].color }

    /// Text and icons in the accent.
    public var accent: Color { accents.text.color }
    /// The accent as a fill, with `onSolid` over it.
    public var solid: Color { accents.solid.color }
    public var onSolid: Color { accents.onSolid.color }
    /// A wash of the accent behind something selected.
    public var selected: Color { accents.tint.opacity(dark ? 0.18 : 0.13).color }

    /// The page behind everything.
    public var page: Color { pageRGBA.color }
    public var pageRGBA: RGBA { dark ? palette.canvas : palette.sunken }
    /// Behind a quiet button that says something, on a card or in a sheet.
    public var quiet: Color { accents.tint.opacity(dark ? 0.17 : 0.1).color }
    /// Under a quiet control without the accent, on a card or in a sheet.
    public var well: Color { dark ? palette.control.color : palette.inverse.opacity(0.055).color }

    /// Beams 0…3 take the spectrum's 1st, 3rd, 5th and 7th colour; further ones the rest.
    public func ray(_ i: Int) -> Color { rayRGBA(i).color }

    public func rayRGBA(_ i: Int) -> RGBA {
        let p = palette
        let all = [p.spectrum1, p.spectrum3, p.spectrum5, p.spectrum7, p.spectrum2, p.spectrum4, p.spectrum6, p.spectrum8]
        return all[((i % 8) + 8) % 8]
    }

    /// The colour of a beam for words and icons on a bar or a card: as it is where it can be read, darker or
    /// lighter where it can't.
    public func rayInk(_ i: Int) -> Color {
        let ray = rayRGBA(i)
        return (HSL(ray).readable(on: palette.overlay, 4.8, lighter: dark) ?? ray).color
    }

    /// Spectrum colours 1…8 in their own order.
    public func spectrum(_ i: Int) -> Color {
        let p = palette
        let all = [p.spectrum1, p.spectrum2, p.spectrum3, p.spectrum4, p.spectrum5, p.spectrum6, p.spectrum7, p.spectrum8]
        return all[((i - 1) % 8 + 8) % 8].color
    }

    public func tone(_ t: Tone) -> Color { toneRGBA(t).color }

    public func toneRGBA(_ t: Tone) -> RGBA {
        switch t {
        case .accent: accents.text
        case .success: palette.success
        case .warning: palette.warning
        case .danger: palette.danger
        case .info: palette.info
        case .neutral: palette.neutral
        }
    }

    /// The core's `tint` of a file: "type-video", "type-audio"…
    public func type(_ tint: String) -> Color { typeRGBA(tint).color }

    public func typeRGBA(_ tint: String) -> RGBA {
        switch tint {
        case "type-video": palette.typeVideo
        case "type-audio": palette.typeAudio
        case "type-image": palette.typeImage
        case "type-archive": palette.typeArchive
        case "type-document": palette.typeDocument
        case "type-program": palette.typeProgram
        default: palette.typeOther
        }
    }
}

private struct ThemeKey: EnvironmentKey {
    static let defaultValue = Theme(dark: true)
}

extension EnvironmentValues {
    public var theme: Theme {
        get { self[ThemeKey.self] }
        set { self[ThemeKey.self] = newValue }
    }
}
