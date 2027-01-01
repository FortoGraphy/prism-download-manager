import PrismCore
import PrismShared
import SwiftUI
import UIKit

// The look of the whole app, made in one place from the settings and the system. Every view
// reads `@Environment(\.theme)` and, before it moves anything, `@Environment(\.calm)`.

private struct CalmKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// Nothing moves: Reduce Motion, Low Power Mode, Lightweight mode or Prism's own setting.
    /// Changes then only fade, at most 120 ms, and beams don't flow.
    var calm: Bool {
        get { self[CalmKey.self] }
        set { self[CalmKey.self] = newValue }
    }
}

/// How things move in Prism: short, a spring that doesn't swing over, and a new touch takes over
/// at any moment.
enum Moves {
    static func change(_ calm: Bool) -> Animation {
        calm ? .easeOut(duration: 0.12) : .spring(duration: Pace.slow, bounce: 0)
    }

    static func quick(_ calm: Bool) -> Animation {
        calm ? .easeOut(duration: 0.1) : .spring(duration: Pace.base, bounce: 0)
    }

    /// Something that comes from an edge; only fades when calm.
    static func from(_ edge: Edge, _ calm: Bool) -> AnyTransition {
        calm ? .opacity : .move(edge: edge).combined(with: .opacity)
    }
}

/// Low Power Mode and a phone that has become hot, followed: then nothing moves for pleasure.
/// Downloads go on as fast as before.
@Observable
final class SavingPower {
    private(set) var on = SavingPower.now
    @ObservationIgnored private var watchers: [any NSObjectProtocol] = []

    init() {
        watchers = [Notification.Name.NSProcessInfoPowerStateDidChange, ProcessInfo.thermalStateDidChangeNotification].map {
            NotificationCenter.default.addObserver(forName: $0, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.look() }
            }
        }
    }

    private func look() {
        let now = Self.now
        if now != on { on = now }
    }

    private static var now: Bool { needed(lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled, heat: ProcessInfo.processInfo.thermalState) }

    nonisolated static func needed(lowPower: Bool, heat: ProcessInfo.ThermalState) -> Bool { lowPower || heat == .serious || heat == .critical }
}

struct LookModifier: ViewModifier {
    @Held var settings: AppSettings?

    @State private var saving = SavingPower()
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    private var theme: Theme {
        Theme(
            dark: scheme == .dark,
            accent: settings?.accent ?? "prism",
            customAccent: settings?.customAccent ?? "",
            glass: (settings?.glass ?? true) && !reduceTransparency,
            lightweight: settings?.lightweight ?? false,
            scale: Double(settings?.uiScale ?? 100) / 100,
            moreContrast: contrast == .increased
        )
    }

    private var calm: Bool {
        if saving.on || settings?.lightweight == true { return true }
        return switch settings?.motion ?? .system {
        case .system: reduceMotion
        case .full: false
        case .reduced: true
        }
    }

    func body(content: Content) -> some View {
        let _ = Self.nameBars
        content
            .environment(\.theme, theme)
            .environment(\.calm, calm)
            .environment(\.locale, Language.shared.locale)
            .tint(theme.accent)
            .foregroundStyle(theme.text)
            .onChange(of: settings?.theme ?? .system, initial: true) { _, choice in Self.apply(choice) }
    }

    /// The names in the system's bars have Prism's letters. Before the first bar is made.
    static let nameBars: Void = {
        let bar = UINavigationBar.appearance()
        bar.titleTextAttributes = [.font: TextStyle.headline.uiFont(most: 24)]
        bar.largeTitleTextAttributes = largeName
    }()

    private static var largeName: [NSAttributedString.Key: Any] { [.font: TextStyle.title.uiFont(most: TextStyle.title.most ?? 44), .kern: -0.6] }

    /// The system's bar has one line for a name and cuts what doesn't fit. A name that only just fits
    /// counts as too long: the bar's own margins and letter spacing differ a little between versions.
    static func fitsBar(_ name: String, width: CGFloat) -> Bool { (name as NSString).size(withAttributes: largeName).width <= (width - 40) * 0.92 }

    /// Through the windows, so the keyboard and the system's own sheets match too.
    static func apply(_ choice: ThemeChoice) {
        let style: UIUserInterfaceStyle = switch choice {
        case .system: .unspecified
        case .dark: .dark
        case .light: .light
        }
        for scene in UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }) {
            for window in scene.windows where window.overrideUserInterfaceStyle != style { window.overrideUserInterfaceStyle = style }
        }
    }
}

extension View {
    /// Prism's look for everything inside. Once, at the root of a window.
    func prismLook(_ settings: AppSettings?) -> some View { modifier(LookModifier(settings: settings)) }
}

/// Sizes every screen shares.
enum Look {
    /// Between groups of a page, and between a group's name and its card.
    static let group: CGFloat = 24
    static let name: CGFloat = 8
    /// Corners: a card, a thing inside of it, a sheet, a bar.
    static let card: CGFloat = 22
    static let inner: CGFloat = 14
    static let sheet: CGFloat = 32
    static let bar: CGFloat = 26
    /// Heights.
    static let row: CGFloat = 56
    static let button: CGFloat = 50
    static let small: CGFloat = 40
    static let tile: CGFloat = 40

    /// The system draws Liquid Glass itself.
    static let liquid: Bool = if #available(iOS 26, *) { true } else { false }
}

/// The page behind everything: the canvas with a breath of the accent in the corners. It is one
/// picture for the whole window, also when it is drawn in parts (the tabs beside the rail).
struct Backdrop: View {
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack {
            theme.page
            PageLight(edge: .top)
            PageLight(edge: .bottom)
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// The light of the page in its upper or lower corner.
private struct PageLight: View {
    let edge: VerticalEdge
    @Environment(\.theme) private var theme
    @Environment(\.room) private var room

    var body: some View {
        if !theme.lightweight {
            GeometryReader { g in
                let width = max(g.size.width, 1)
                let far = min(max(width + room.rail, 320), 900)
                let x = -room.rail / width
                if edge == .top {
                    glow(theme.accents.solid, theme.dark ? 0.3 : 0.26, at: UnitPoint(x: x, y: 0), radius: far * (theme.dark ? 0.92 : 1.1))
                } else {
                    glow(theme.palette.spectrum4, theme.dark ? 0.13 : 0.2, at: UnitPoint(x: x, y: 1), radius: far * (theme.dark ? 0.8 : 0.95))
                }
            }
        }
    }

    /// Falls off softly, so no ring shows where it ends.
    private func glow(_ color: RGBA, _ most: Double, at corner: UnitPoint, radius: CGFloat) -> some View {
        let steps: [(Double, Double)] = [(0, 1), (0.2, 0.74), (0.4, 0.46), (0.6, 0.23), (0.8, 0.07), (1, 0)]
        return RadialGradient(
            stops: steps.map { .init(color: color.opacity(most * $0.1).color, location: $0.0) }, center: corner, startRadius: 0, endRadius: radius
        )
    }
}

/// The page itself, laid over the content that has gone under a bar and fading into it: nothing
/// collides with the clock or with what is written in the bar, and without content nothing shows.
struct EdgeVeil: View {
    let edge: VerticalEdge
    /// How much of it, from the edge, hides what is under it; the rest fades out.
    var solid = 0.66
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack {
            theme.page
            PageLight(edge: edge)
        }
        .mask {
            LinearGradient(
                stops: [.init(color: .black, location: 0), .init(color: .black.opacity(0.97), location: solid), .init(color: .black.opacity(0.55), location: solid + (1 - solid) * 0.5), .init(color: .clear, location: 1)],
                startPoint: edge == .top ? .top : .bottom, endPoint: edge == .top ? .bottom : .top
            )
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

// ----- glass

/// What the things in it stand on. On the page controls are glass; on a card, in a sheet or on a
/// bar they are plain fills, because glass on glass can't be read.
enum Surface {
    case page, card
}

private struct SurfaceKey: EnvironmentKey {
    static let defaultValue = Surface.page
}

extension EnvironmentValues {
    var surface: Surface {
        get { self[SurfaceKey.self] }
        set { self[SurfaceKey.self] = newValue }
    }
}

enum GlassKind {
    /// A bar or a floating card: doesn't react to the finger.
    case bar
    /// Something to tap.
    case control
    /// Picked among others: a wash of the accent.
    case chosen
    /// The main thing: filled with the accent, text in `theme.onSolid`.
    case accent
    /// Over a video or a picture, and for messages: dark in both themes, text is white.
    case dark

    var taps: Bool { self != .bar && self != .dark }
}

extension View {
    /// A bar or a card that floats over content.
    func glassPlate(radius: CGFloat = Look.bar) -> some View {
        surface(.card).modifier(GlassSurface(kind: .bar, shape: RoundedRectangle(cornerRadius: radius, style: .continuous)))
    }

    func glassCapsule(_ kind: GlassKind = .control) -> some View { glass(kind, in: Capsule()) }
    func glassCircle(_ kind: GlassKind = .control) -> some View { glass(kind, in: Circle()) }
    func glass(_ kind: GlassKind = .control, in shape: some InsettableShape) -> some View { modifier(GlassSurface(kind: kind, shape: shape)) }

    func surface(_ surface: Surface) -> some View { environment(\.surface, surface) }

    /// In a `GlassGroup`: this shape turns into the next one with the same name.
    @ViewBuilder func glassID(_ id: some Hashable & Sendable, in space: Namespace.ID) -> some View {
        if #available(iOS 26, *) { glassEffectID(id, in: space) } else { self }
    }
}

/// Glass things next to each other: drawn together, and they flow into each other when they move.
/// It lays nothing out; put a stack inside.
struct GlassGroup<Content: View>: View {
    var spacing: CGFloat = 4
    @ViewBuilder let content: Content
    @Environment(\.theme) private var theme
    @Environment(\.surface) private var surface

    var body: some View {
        if #available(iOS 26, *), theme.glass, surface == .page {
            GlassEffectContainer(spacing: spacing) { content }
        } else {
            content
        }
    }
}

/// The one place that decides how glass looks: the system's Liquid Glass, a frosted material on
/// older systems, or a solid shape when `theme.glass` is off. The shape is always the same.
struct GlassSurface<S: InsettableShape>: ViewModifier {
    let kind: GlassKind
    let shape: S
    @Environment(\.theme) private var theme
    @Environment(\.surface) private var surface

    func body(content: Content) -> some View {
        if kind.taps {
            // Controls hold nothing that could be lost, and the glass has to feel the finger itself.
            if #available(iOS 26, *), theme.glass, surface == .page {
                content.glassEffect(liquid.interactive(), in: shape).overlay { edge }
            } else {
                content.background { fill }.overlay { edge }
            }
        } else {
            // Behind the content, which so stays the same when the setting changes.
            content.background { fill }.overlay { edge }.background { if floats { Shade(shape: shape, dark: theme.dark) } }
        }
    }

    @available(iOS 26, *)
    private var liquid: Glass {
        switch kind {
        case .bar, .control: .regular
        case .chosen: .regular.tint(theme.accents.solid.opacity(theme.dark ? 0.42 : 0.24).color)
        case .accent: .regular.tint(theme.solid)
        case .dark: .regular.tint(Self.night.opacity(0.6).color)
        }
    }

    private static var night: RGBA { RGBA(0.1412, 0.149, 0.1843) }
    /// The frosted plates and the solid ones cast a shadow; the system's glass has its own.
    private var floats: Bool { !theme.lightweight && !(Look.liquid && theme.glass) }

    @ViewBuilder private var fill: some View {
        switch kind {
        case .accent:
            // A little light from above, as on the glass.
            shape.fill(theme.solid).overlay { if !theme.lightweight { shape.fill(LinearGradient(colors: [.white.opacity(0.14), .white.opacity(0)], startPoint: .top, endPoint: .bottom)) } }
        case .chosen:
            shape.fill(surface == .page ? theme.page : .clear).overlay(shape.fill(theme.selected))
        case .control where surface == .card:
            shape.fill(theme.well)
        case .control:
            if theme.glass { frosted(theme.dark ? theme.palette.controlPressed : RGBA.white.opacity(0.62)) } else { shape.fill(theme.dark ? theme.overlay : theme.raised) }
        case .bar:
            if theme.glass { plate(theme.palette.glassTint) } else { shape.fill(theme.glassSolidStrong) }
        case .dark:
            // White text on it has to be read over a white page too, so more than a tint.
            if theme.glass { plate(Self.night.opacity(0.4)).overlay(shape.fill(Self.night.opacity(0.66).color)) } else { shape.fill(Self.night.color) }
        }
    }

    @ViewBuilder private func plate(_ tint: RGBA) -> some View {
        if #available(iOS 26, *) { Color.clear.glassEffect(liquid, in: shape) } else { frosted(tint) }
    }

    private func frosted(_ tint: RGBA) -> some View { shape.fill(.ultraThinMaterial).overlay(shape.fill(tint.color)) }

    @ViewBuilder private var edge: some View {
        let glass = Look.liquid && theme.glass && surface == .page
        switch kind {
        case .chosen: shape.strokeBorder(theme.accent.opacity(glass ? 0.55 : 0.8), lineWidth: 1).allowsHitTesting(false)
        case .control where surface == .page && !glass: shape.strokeBorder(theme.border, lineWidth: 1).allowsHitTesting(false)
        case .bar where !(Look.liquid && theme.glass): shape.strokeBorder(theme.border, lineWidth: 1).allowsHitTesting(false)
        case .dark where !(Look.liquid && theme.glass): shape.strokeBorder(.white.opacity(0.14), lineWidth: 1).allowsHitTesting(false)
        default: EmptyView()
        }
    }
}

/// The shadow of a plate: only around it and of a shape of its own. A shadow of the glass itself
/// would take away what is behind it, and with it the blur.
private struct Shade<S: InsettableShape>: View {
    let shape: S
    let dark: Bool

    var body: some View {
        shape.fill(.black)
            .shadow(color: .black.opacity(dark ? 0.45 : 0.14), radius: 18, y: 8)
            .mask { Rectangle().padding(-60).overlay(shape.blendMode(.destinationOut)).compositingGroup() }
            .allowsHitTesting(false)
    }
}
