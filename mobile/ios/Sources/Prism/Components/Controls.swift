import PrismCore
import PrismShared
import SwiftUI

/// A filter or a choice that can be on.
struct Chip: View {
    let title: String
    var icon: String?
    var count: Int?
    var on: Bool
    let action: () -> Void

    init(_ title: String, icon: String? = nil, count: Int? = nil, on: Bool, action: @escaping () -> Void) {
        self.title = title
        self.icon = icon
        self.count = count
        self.on = on
        self.action = action
    }

    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                if let icon { Icon(icon, size: 18) }
                Text(title).type(.label).fontWeight(on ? .semibold : .medium).lineLimit(1).fixedSize()
                if let count { Text("\(count)").type(.tiny, digits: true).foregroundStyle(on ? theme.accent : theme.text3) }
            }
            .padding(.horizontal, 15)
            .frame(minHeight: Look.small)
            .foregroundStyle(on ? theme.text : theme.text2)
            .glassCapsule(on ? .chosen : .control)
            .contentShape(Rectangle().inset(by: -2))
        }
        .buttonStyle(PressStyle(glass: true))
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// Chips in a row that scrolls sideways to the edges of the screen.
struct ChipRow<Content: View>: View {
    var inset: CGFloat = 20
    var gap: CGFloat = 8
    @ViewBuilder let content: Content

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            GlassGroup { HStack(spacing: gap) { content } }.padding(.horizontal, inset).padding(.vertical, 12)
        }
        // Room for the shadow of the glass, which so isn't cut; the row itself isn't higher.
        .padding(.vertical, -10)
        .padding(.horizontal, -inset)
    }
}

/// One of a few choices. With long names or large text the choices go under each other.
struct Segments<Value: Hashable>: View {
    struct Option: Identifiable {
        var value: Value
        var title: String
        var icon: String?
        var id: Value { value }

        init(_ value: Value, _ title: String, icon: String? = nil) {
            self.value = value
            self.title = title
            self.icon = icon
        }
    }

    let label: String
    let options: [Option]
    @Binding var value: Value

    init(_ label: String, _ options: [Option], value: Binding<Value>) {
        self.label = label
        self.options = options
        _value = value
    }

    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Namespace private var space

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 4) { cells(grow: false) }.frame(maxWidth: .infinity)
            VStack(spacing: 4) { cells(grow: true) }
        }
        .padding(4)
        .background(theme.dark ? theme.control : theme.well, in: RoundedRectangle(cornerRadius: 23, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }

    private func cells(grow: Bool) -> some View {
        ForEach(options) { o in
            let on = o.value == value
            Button {
                withAnimation(Moves.quick(calm)) { value = o.value }
            } label: {
                HStack(spacing: 8) {
                    if let icon = o.icon { Icon(icon, size: 18) }
                    Text(o.title).type(.label).fontWeight(on ? .semibold : .medium).lineLimit(1).fixedSize()
                }
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: 38)
                .foregroundStyle(on ? theme.text : theme.text2)
                .background {
                    if on {
                        RoundedRectangle(cornerRadius: 19, style: .continuous)
                            .fill(theme.dark ? theme.palette.controlPressed.color : theme.raised)
                            .shadow(color: .black.opacity(theme.lightweight ? 0 : theme.dark ? 0.2 : 0.12), radius: 3, y: 1)
                            .matchedGeometryEffect(id: "on", in: space)
                    }
                }
                .contentShape(Rectangle().inset(by: -4))
            }
            .buttonStyle(PressStyle())
            .accessibilityAddTraits(on ? .isSelected : [])
        }
    }
}

/// `Toggle(…).toggleStyle(.prism)`: the title at the left, Prism's switch at the right.
struct PrismToggleStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View { PrismSwitch(configuration: configuration) }
}

/// A view of its own: a style doesn't always get the theme of the place it is used in.
private struct PrismSwitch: View {
    let configuration: ToggleStyleConfiguration
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        Button {
            withAnimation(Moves.quick(calm)) { configuration.isOn.toggle() }
        } label: {
            HStack(spacing: 14) {
                configuration.label.frame(maxWidth: .infinity, alignment: .leading)
                Capsule()
                    .fill(configuration.isOn ? theme.solid : theme.switchOff)
                    .frame(width: 52, height: 32)
                    .overlay(alignment: configuration.isOn ? .trailing : .leading) {
                        Circle()
                            .fill(configuration.isOn && theme.accents.onSolid != .white ? theme.onSolid : .white)
                            .shadow(color: .black.opacity(0.3), radius: 1.5, y: 1)
                            .frame(width: 26, height: 26)
                            .padding(3)
                    }
            }
            .frame(minHeight: 44)
            .opacity(enabled ? 1 : 0.4)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityRepresentation { Toggle(isOn: configuration.$isOn) { configuration.label } }
    }
}

extension ToggleStyle where Self == PrismToggleStyle {
    static var prism: PrismToggleStyle { PrismToggleStyle() }
}

/// A slider with its name and value above it.
struct ValueSlider: View {
    let title: String
    @Binding var value: Double
    let range: ClosedRange<Double>
    var step: Double?
    /// "80 %", "1,5×".
    let text: (Double) -> String
    /// After the finger is lifted: the moment to save it.
    let done: () -> Void

    init(
        _ title: String, value: Binding<Double>, range: ClosedRange<Double>, step: Double? = nil, text: @escaping (Double) -> String,
        done: @escaping () -> Void = {}
    ) {
        self.title = title
        _value = value
        self.range = range
        self.step = step
        self.text = text
        self.done = done
    }

    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(title).type(.body)
                Spacer(minLength: 12)
                Text(text(value)).type(.label, digits: true).foregroundStyle(theme.text2)
            }
            .accessibilityHidden(true)
            slider
                .tint(theme.solid)
                .frame(minHeight: 44)
                .accessibilityLabel(title)
                .accessibilityValue(text(value))
        }
    }

    @ViewBuilder private var slider: some View {
        if let step {
            Slider(value: $value, in: range, step: step) { if !$0 { done() } }
        } else {
            Slider(value: $value, in: range) { if !$0 { done() } }
        }
    }
}

/// The square of a list where several things can be picked.
struct CheckMark: View {
    let on: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 8, style: .continuous)
        shape
            .fill(on ? theme.solid : .clear)
            .overlay { if !on { shape.strokeBorder(theme.borderStrong, lineWidth: 2) } }
            .overlay { if on { Icon("check", size: 17, grows: false).foregroundStyle(theme.onSolid) } }
            .frame(width: 26, height: 26)
            .accessibilityHidden(true)
    }
}
