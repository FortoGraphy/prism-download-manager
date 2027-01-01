import PrismCore
import PrismShared
import SwiftUI

/// Pressed: a touch smaller, at once. Every button of the app has it.
struct PressStyle: ButtonStyle {
    var scale: CGFloat = 0.97
    /// Its label is glass that answers the finger by itself (iOS 26); then nothing is added.
    var glass = false
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme
    @Environment(\.surface) private var surface

    func makeBody(configuration: Configuration) -> some View {
        let quiet = glass && Look.liquid && theme.glass && surface == .page
        configuration.label.measured()
            .scaleEffect(configuration.isPressed && !calm && !quiet ? scale : 1)
            .opacity(configuration.isPressed && !quiet ? 0.7 : 1)
            .animation(configuration.isPressed ? nil : Moves.quick(calm), value: configuration.isPressed)
    }
}

/// For the tabs of the bar: the finger is answered by light alone, nothing gets smaller or moves.
struct StillStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.measured().opacity(configuration.isPressed ? 0.7 : 1).animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}

/// A button that can't run twice: it is locked from the tap until its work is done, and a
/// moment longer so a double tap counts as one.
struct OnceButton<Label: View>: View {
    var role: ButtonRole?
    /// The label is glass (`PressStyle.glass`).
    var glass = false
    let action: () async -> Void
    /// `busy`: the work takes long enough to be worth showing.
    @ViewBuilder let label: (_ busy: Bool) -> Label

    @State private var running = false
    @State private var slow = false

    var body: some View {
        Button(role: role) {
            guard !running else { return }
            running = true
            Task {
                let tell = Task {
                    try await Task.sleep(for: .milliseconds(300))
                    // The work can have ended between the end of the sleep and this line; then nobody
                    // would take the wheel away again.
                    try Task.checkCancellation()
                    slow = true
                }
                let start = ContinuousClock.now
                await action()
                tell.cancel()
                let rest = .milliseconds(350) - (ContinuousClock.now - start)
                if rest > .zero { try? await Task.sleep(for: rest) }
                slow = false
                running = false
            }
        } label: {
            label(slow)
        }
        // It keeps its taps also while it works (the guard above): not hittable, it would let the second
        // one of a double tap through to what lies under it.
        .buttonStyle(PressStyle(glass: glass))
        .accessibilityValue(slow ? t("Working") : "")
    }
}

/// Takes every tap and does nothing: behind the buttons of a sheet, where a tap between them would
/// reach what has scrolled under them, and over what must not be tapped at the moment.
struct TapSink: View {
    var body: some View { Color.clear.contentShape(Rectangle()).onTapGesture {}.accessibilityHidden(true) }
}

/// The buttons with a name.
struct ActionButton: View {
    enum Kind {
        /// The one main thing of a screen.
        case primary
        case secondary
        /// Text only.
        case ghost
        /// Deletes something.
        case danger
    }

    let title: String
    var icon: String?
    var kind: Kind
    var small: Bool
    var wide: Bool
    let action: () async -> Void

    init(
        _ title: String, icon: String? = nil, kind: Kind = .primary, small: Bool = false, wide: Bool = false,
        action: @escaping () async -> Void
    ) {
        self.title = title
        self.icon = icon
        self.kind = kind
        self.small = small
        self.wide = wide
        self.action = action
    }

    @Environment(\.theme) private var theme
    @Environment(\.surface) private var surface
    @Environment(\.isEnabled) private var enabled
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        OnceButton(role: kind == .danger ? .destructive : nil, glass: kind != .ghost, action: action) { busy in
            HStack(spacing: small ? 7 : 9) {
                if busy {
                    ProgressView().controlSize(.small).tint(color)
                } else if let icon {
                    Icon(icon, size: small ? 18 : 20)
                }
                Text(title)
                    // Still big with the largest letters, but the whole name stays, and so does the panel over it.
                    .type(small ? .label : .button, top: small ? 23 : 26)
                    .fontWeight(small ? .semibold : nil)
                    .multilineTextAlignment(.center)
                    .lineLimit(letters.isAccessibilitySize ? 4 : small ? 1 : 3)
                    .minimumScaleFactor(small ? 0.8 : 1)
            }
            .padding(.horizontal, kind == .ghost ? 8 : small ? 16 : 20)
            .padding(.vertical, small ? 4 : 8)
            .frame(maxWidth: wide ? .infinity : nil, minHeight: small ? Look.small : Look.button)
            // Switched off it is grey, with words that can still be read.
            .foregroundStyle(enabled || kind == .ghost ? color : theme.text2)
            .modifier(ButtonBack(kind: kind, off: !enabled))
            .opacity(enabled || kind != .ghost ? 1 : 0.5)
            // What scrolls under a button that waits doesn't show through its name.
            .background { if !enabled, kind == .primary { Capsule().fill(surface == .page ? theme.page : theme.overlay) } }
            // A small one is lower than a finger needs.
            .contentShape(Rectangle().inset(by: small ? -2 : 0))
        }
    }

    private var color: Color {
        switch kind {
        case .primary: theme.onSolid
        // On the page it is glass; on a card a wash of the accent, so it is seen as a button.
        case .secondary: surface == .page ? theme.text : theme.accent
        case .ghost: theme.accent
        case .danger: theme.danger
        }
    }
}

private struct ButtonBack: ViewModifier {
    let kind: ActionButton.Kind
    var off = false
    @Environment(\.theme) private var theme
    @Environment(\.surface) private var surface

    func body(content: Content) -> some View {
        switch kind {
        case .primary where off, .secondary where off, .danger where off: content.background(theme.control, in: Capsule())
        case .primary: content.glassCapsule(.accent)
        case .ghost: content
        case .secondary where surface == .card: content.background(theme.quiet, in: Capsule())
        case .danger where surface == .card: content.background(theme.danger.opacity(theme.dark ? 0.16 : 0.09), in: Capsule())
        case .secondary, .danger: content.glassCapsule()
        }
    }
}

/// A button with only an icon. `label` is what VoiceOver reads; it is never optional.
struct IconButton: View {
    enum Kind {
        /// With a frame, as in headers.
        case framed
        case bare
        /// A bare one in the accent, at the end of a row.
        case accent
    }

    let icon: String
    let label: String
    var kind: Kind
    var size: CGFloat
    /// Something needs attention: a dot in the corner.
    var dot: Bool
    let action: () async -> Void

    init(_ icon: String, _ label: String, kind: Kind = .framed, size: CGFloat = 22, dot: Bool = false, action: @escaping () async -> Void) {
        self.icon = icon
        self.label = label
        self.kind = kind
        self.size = size
        self.dot = dot
        self.action = action
    }

    var body: some View {
        OnceButton(glass: kind == .framed, action: action) { busy in
            IconPlate(icon: icon, kind: kind, size: size, dot: dot, busy: busy)
        }
        .accessibilityLabel(label)
    }
}

/// The look of `IconButton`, also for the label of a `Menu`.
struct IconPlate: View {
    let icon: String
    var kind = IconButton.Kind.framed
    var size: CGFloat = 22
    var dot = false
    var busy = false
    @Environment(\.theme) private var theme
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        ZStack {
            if busy {
                ProgressView().controlSize(.small)
            } else {
                Icon(icon, size: size, grows: false)
            }
        }
        .foregroundStyle(kind == .accent ? theme.accent : theme.text)
        .frame(width: 44, height: 44)
        .modifier(PlateBack(on: kind == .framed))
        .overlay(alignment: .topTrailing) {
            if dot { Circle().fill(theme.danger).frame(width: 9, height: 9).overlay(Circle().stroke(theme.page, lineWidth: 2)).offset(x: -8, y: 8) }
        }
        .opacity(enabled ? 1 : 0.4)
        .contentShape(Rectangle())
    }

    /// On the page a glass circle; on a card a smaller plain one, with the same room for a finger.
    private struct PlateBack: ViewModifier {
        let on: Bool
        @Environment(\.surface) private var surface
        @Environment(\.theme) private var theme

        func body(content: Content) -> some View {
            if !on { content } else if surface == .page { content.glassCircle() } else { content.background { Circle().inset(by: 3).fill(theme.well) } }
        }
    }
}
