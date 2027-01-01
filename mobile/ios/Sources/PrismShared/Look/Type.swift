import CoreText
import SwiftUI
import UIKit

/// The text styles of the app. Sizes are for the system's default text size and grow with it.
public enum TextStyle: Sendable {
    /// The total speed next to the prism.
    case hero
    /// The name of a screen.
    case title
    /// Titles of sheets and big empty states.
    case title2
    /// Section titles.
    case headline
    case body
    /// Names in lists.
    case strong
    case button
    /// Chips, small buttons, segments.
    case label
    /// The second line of rows.
    case caption
    /// Labels under icons, badges.
    case tiny
    /// The one of them that is chosen.
    case tinyBold
    /// Addresses, checksums, logs.
    case mono

    struct Spec {
        var font: String
        var size: Double
        var base: Font.TextStyle
        var weight: Font.Weight
        var tracking: Double = 0
        var mono = false
    }

    var spec: Spec {
        switch self {
        case .hero: Spec(font: "InterDisplay-Bold", size: 46, base: .largeTitle, weight: .bold, tracking: -0.03)
        case .title: Spec(font: "InterDisplay-Bold", size: 30, base: .title, weight: .bold, tracking: -0.02)
        case .title2: Spec(font: "InterDisplay-SemiBold", size: 22, base: .title2, weight: .semibold, tracking: -0.015)
        case .headline: Spec(font: "Inter-SemiBold", size: 18, base: .headline, weight: .semibold, tracking: -0.01)
        case .body: Spec(font: "Inter-Regular", size: 16, base: .body, weight: .regular)
        case .strong: Spec(font: "Inter-SemiBold", size: 16, base: .body, weight: .semibold)
        case .button: Spec(font: "Inter-SemiBold", size: 16, base: .body, weight: .semibold)
        case .label: Spec(font: "Inter-Medium", size: 15, base: .callout, weight: .medium)
        case .caption: Spec(font: "Inter-Regular", size: 13, base: .footnote, weight: .regular)
        case .tiny: Spec(font: "Inter-Medium", size: 12, base: .caption, weight: .medium)
        case .tinyBold: Spec(font: "Inter-Bold", size: 12, base: .caption, weight: .bold)
        case .mono: Spec(font: "JetBrainsMono-Regular", size: 12.5, base: .footnote, weight: .regular, mono: true)
        }
    }

    /// `scale`: Prism's own text size (1 = 100 %).
    public func font(scale: Double = 1) -> Font {
        let s = spec
        guard PrismFonts.ready else {
            return .system(size: s.size * scale, weight: s.weight, design: s.mono ? .monospaced : .default)
        }
        return .custom(s.font, size: s.size * scale, relativeTo: s.base)
    }

    /// Always this large, whatever the letters of the system are: names under icons, where there is no
    /// more room. (Held for a moment they are shown large, see `shownLarge`.)
    public func fixed(scale: Double) -> Font {
        let s = spec
        return PrismFonts.ready ? .custom(s.font, fixedSize: s.size * scale) : .system(size: s.size * scale, weight: s.weight)
    }

    /// How big it gets at most, in points. The name of a screen shares its line with buttons, and the
    /// speed its room with the prism; both begin big and need no accessibility size to be read. 44 is
    /// Apple's Large Title at the first of those sizes (Human Interface Guidelines › Typography), and
    /// where the names in the system's bars stop too (`Look.nameBars`).
    public var most: Double? {
        switch self {
        case .hero: 60
        case .title: 44
        default: nil
        }
    }

    /// The same as `font`, but not over `most` or, in this one place, `top`. The size is counted here, so a
    /// parent can't undo it.
    @MainActor
    public func font(scale: Double, letters: DynamicTypeSize, top: Double? = nil) -> Font {
        guard let most = top ?? most else { return font(scale: scale) }
        let s = spec
        let size = points(scale: scale, letters: letters, most: most)
        return PrismFonts.ready ? .custom(s.font, fixedSize: size) : .system(size: size, weight: s.weight)
    }

    /// The same letters, smaller when the longest word of `text` wouldn't fit into `width`: it would be
    /// broken or run out of the screen.
    @MainActor
    public func font(_ text: String, within width: Double, scale: Double = 1, letters: DynamicTypeSize) -> Font {
        let s = spec
        let size = points(for: text, within: width, scale: scale, letters: letters)
        return PrismFonts.ready ? .custom(s.font, fixedSize: size) : .system(size: size, weight: s.weight)
    }

    @MainActor
    public func points(for text: String, within width: Double, scale: Double = 1, letters: DynamicTypeSize) -> Double {
        let s = spec
        let size = points(scale: scale, letters: letters, most: most ?? 60)
        let font = (PrismFonts.ready ? UIFont(name: s.font, size: size) : nil) ?? .systemFont(ofSize: size, weight: .bold)
        // Chinese has no spaces, and a line may end after any of its characters.
        let words = text.split(separator: " ").flatMap { w in w.unicodeScalars.contains { $0.properties.isIdeographic } ? w.map(String.init) : [String(w)] }
        let widest = words.map { ($0 as NSString).size(withAttributes: [.font: font]).width }.max() ?? 0
        // A little less than the place: letters may reach out of their measured width.
        return widest <= width * 0.97 ? size : max(size * 0.4, size * width * 0.97 / widest)
    }

    @MainActor
    public func points(scale: Double = 1, letters: DynamicTypeSize, most: Double) -> Double {
        let s = spec
        let style: UIFont.TextStyle = self == .hero ? .largeTitle : .title1
        let traits = UITraitCollection(preferredContentSizeCategory: letters.category)
        return min(most, UIFontMetrics(forTextStyle: style).scaledValue(for: s.size * scale, compatibleWith: traits))
    }
}

extension DynamicTypeSize {
    var category: UIContentSizeCategory {
        switch self {
        case .xSmall: .extraSmall
        case .small: .small
        case .medium: .medium
        case .large: .large
        case .xLarge: .extraLarge
        case .xxLarge: .extraExtraLarge
        case .xxxLarge: .extraExtraExtraLarge
        case .accessibility1: .accessibilityMedium
        case .accessibility2: .accessibilityLarge
        case .accessibility3: .accessibilityExtraLarge
        case .accessibility4: .accessibilityExtraExtraLarge
        case .accessibility5: .accessibilityExtraExtraExtraLarge
        @unknown default: .large
        }
    }
}

@MainActor
private struct TypeModifier: ViewModifier {
    let style: TextStyle
    let digits: Bool
    let most: Double
    let still: Bool
    let top: Double?
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var letters

    func body(content: Content) -> some View {
        let scale = min(theme.scale, most)
        let font = still ? style.fixed(scale: scale) : style.font(scale: scale, letters: letters, top: top)
        content
            .font(digits ? font.monospacedDigit() : font)
            .tracking(style.spec.tracking * style.spec.size * scale)
    }
}

extension View {
    /// Sets the font. `digits`: numbers that change don't move the text around them. `most`: how far
    /// Prism's own text size enlarges it, for places that can't grow (the bar at the bottom); `still`:
    /// the system's text size doesn't. `top`: never over so many points, whatever enlarges it.
    @MainActor
    public func type(_ style: TextStyle, digits: Bool = false, most: Double = 10, still: Bool = false, top: Double? = nil) -> some View {
        modifier(TypeModifier(style: style, digits: digits, most: most, still: still, top: top))
    }
}

extension TextStyle {
    /// For what UIKit draws: the names in the system's bars.
    @MainActor
    public func uiFont(most: Double) -> UIFont {
        let s = spec
        let font = PrismFonts.ready ? UIFont(name: s.font, size: s.size) : nil
        return UIFontMetrics(forTextStyle: .body).scaledFont(for: font ?? .systemFont(ofSize: s.size, weight: .semibold), maximumPointSize: most)
    }
}

/// Inter and JetBrains Mono from the app. Extensions read them from the app around them.
public enum PrismFonts {
    static let names = [
        "Inter-Regular", "Inter-Medium", "Inter-SemiBold", "Inter-Bold", "InterDisplay-SemiBold", "InterDisplay-Bold",
        "JetBrainsMono-Regular", "JetBrainsMono-Medium", "JetBrainsMono-SemiBold",
    ]

    /// False when the files are missing or the system refused them; then the system font is used.
    public static let ready: Bool = {
        // From UIAppFonts in Info.plist.
        if available() { return true }
        let urls = names.compactMap { AppFiles.url("Fonts/\($0).ttf") }
        guard !urls.isEmpty else { return false }
        for url in urls { CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil) }
        return available()
    }()

    private static func available() -> Bool {
        let font = CTFontCreateWithName("Inter-Regular" as CFString, 12, nil)
        return (CTFontCopyPostScriptName(font) as String) == "Inter-Regular"
    }
}
