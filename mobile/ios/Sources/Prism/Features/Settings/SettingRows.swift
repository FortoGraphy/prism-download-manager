import PrismCore
import PrismShared
import SwiftUI

/// One group of the schema: its name and a card with its rows. Rows for the advanced come after
/// "More settings".
struct SettingGroup: View {
    let section: String
    let group: SettingsGroup
    let values: Values
    @Environment(\.calm) private var calm

    var body: some View {
        let desk = SettingsDesk.shared
        let shown = group.rows.filter { values.shows($0) }
        let basic = shown.filter { !$0.advanced }
        let more = shown.filter(\.advanced)
        let key = section + "/" + (group.title ?? "")
        let open = desk.opened.contains(key) || basic.isEmpty
        if !shown.isEmpty {
            if let title = group.title, !title.isEmpty { SettingTitle(t(key: title)) } else { Color.clear.frame(height: 8) }
            SettingCard(rows: open ? basic + more : basic, values: values) {
                if !more.isEmpty, !basic.isEmpty {
                    SettingRule()
                    MoreButton(open: open) {
                        withAnimation(Moves.change(calm)) {
                            if desk.opened.remove(key) == nil { desk.opened.insert(key) }
                        }
                    }
                }
            }
        }
    }
}

private struct MoreButton: View {
    let open: Bool
    let action: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Text(open ? t("Fewer settings") : t("More settings")).type(.label)
                Icon("chevron-down", size: 17).rotationEffect(.degrees(open ? 180 : 0))
                Spacer(minLength: 0)
            }
            .foregroundStyle(theme.accent)
            .padding(.horizontal, 16)
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
    }
}

/// Rows on one surface with lines between them.
struct SettingCard<Footer: View>: View {
    let rows: [SettingsRow]
    let values: Values
    @ViewBuilder let footer: Footer
    @Environment(\.theme) private var theme

    init(rows: [SettingsRow], values: Values, @ViewBuilder footer: () -> Footer = { EmptyView() }) {
        self.rows = rows
        self.values = values
        self.footer = footer()
    }

    var body: some View {
        Card(padding: 0) {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(rows, id: \.key) { row in
                    SettingRow(row: row, values: values).measured().padding(.horizontal, 16).padding(.vertical, 9)
                        .overlay(alignment: .top) { if row.key != rows.first?.key { SettingRule() } }
                        .transition(.opacity)
                }
                footer
            }
        }
        // An explanation too long for its row stands under the card.
        ForEach(rows.filter(\.explained), id: \.key) { row in
            Text(row.said ?? "").type(.caption).foregroundStyle(theme.text2).padding(.horizontal, 16).padding(.top, 8).transition(.opacity)
                .accessibilityHidden(true)
        }
    }
}

/// Between two rows: from where the text begins to where the controls end.
struct SettingRule: View {
    var body: some View { Hairline().padding(.horizontal, 16) }
}

extension SettingsRow {
    /// Its path, or what else tells it from the others.
    var key: String {
        switch kind {
        case .action(let id): "action." + id
        case .screen(let id): "screen." + id
        case .info(let id): "info." + id
        case .link(let url): "link." + url
        default: path
        }
    }

    /// Its explanation is longer than three lines beside a switch.
    var explained: Bool { said.map { $0.count > 114 } ?? false }

    /// Its explanation as it is shown. The core doesn't know what it calls this device.
    var said: String? { hint.map { t(key: $0, ["device": Phone.kind]) } }

    /// For tests: `setting.<path>`.
    var tag: String { "setting." + (path.isEmpty ? key : path) }
}

/// The name and the explanation at the left (above with large text), the control at the right.
struct SettingLine<Control: View>: View {
    let title: String
    var hint: String?
    /// The control is a text of any length: the explanation gets the whole width under both.
    var under = false
    @ViewBuilder let control: Control
    @Environment(\.dynamicTypeSize) private var size
    @Environment(\.theme) private var theme

    var body: some View {
        if size.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 6) {
                SettingName(title: title, hint: hint)
                control
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 14) {
                    SettingName(title: title, hint: under ? nil : hint).frame(maxWidth: .infinity, alignment: .leading)
                    control
                }
                .frame(minHeight: under && hint != nil ? 28 : 38)
                if under, let hint, !hint.isEmpty {
                    Text(hint).type(.caption).foregroundStyle(theme.text2).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true).padding(.bottom, 4)
                }
            }
        }
    }
}

struct SettingName: View {
    let title: String
    var hint: String?
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).type(.strong)
            if let hint, !hint.isEmpty { Text(hint).type(.caption).foregroundStyle(theme.text2) }
        }
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// One row of the schema with the control of its kind.
struct SettingRow: View {
    let row: SettingsRow
    let values: Values
    @Environment(Actions.self) private var actions
    @Environment(Navigation.self) private var nav

    var body: some View {
        let title = t(key: row.title)
        let hint = row.explained ? nil : row.said
        SwiftUI.Group {
            switch row.kind {
            case .switch(let inverted):
                Toggle(isOn: Binding { values.flag(row.path) != inverted } set: { set(.flag($0 != inverted)) }) { SettingName(title: title, hint: hint) }
                    .toggleStyle(.prism)
            case .segments(let choices):
                VStack(alignment: .leading, spacing: 10) {
                    SettingName(title: title, hint: hint)
                    Segments(title, choices.map { .init($0.value, $0.name) }, value: Binding { picked(choices)?.value ?? "" } set: { set(.json($0)) })
                }
                .padding(.vertical, 4)
            case .choices(let choices):
                ChoiceRow(title: title, hint: hint, choices: choices, picked: picked(choices)) { set(.json($0)) }
            case .number(let min, let max, let step, let unit):
                NumberRow(row: row, value: values.number(row.path), range: Double(min)...Double(max), step: Double(step), unit: unit.map { t(key: $0) }) { set(.number($0)) }
            case .rate:
                RateRow(row: row, value: values.number(row.path))
            case .rates:
                RatesRow(row: row, values: values.numbers(row.path))
            case .slider(let min, let max, let step):
                SliderRow(row: row, value: values.number(row.path), range: Double(min)...Double(max), step: Double(step)) { set(.number($0)) }
            case .text(let placeholder, let secret):
                TextRow(row: row, value: values.text(row.path), placeholder: placeholder ?? "", secret: secret)
            case .tags(let placeholder, let secret):
                TagsRow(row: row, value: values.texts(row.path), placeholder: placeholder ?? "", secret: secret)
            case .folder:
                FolderSettingRow(row: row, value: values.text(row.path))
            case .accent:
                AccentRow(row: row, values: values)
            case .sound(let kind):
                SoundRow(row: row, kind: SoundKind(rawValue: kind) ?? .complete, values: values)
            case .action(let id):
                if let action = SettingAction(rawValue: id) { ActionRow(row: row, action: action) }
            case .screen(let id):
                if let screen = SettingScreen(rawValue: id) {
                    GoRow(title: title, hint: hint) { nav.push(.screen(screen.rawValue)) }
                }
            case .link(let url):
                LinkRow(title: title, hint: hint, url: url)
            case .info(let id):
                if let info = SettingInfo(rawValue: id) { InfoRow(title: title, hint: hint, info: info) }
            }
        }
        .accessibilityIdentifier(row.tag)
    }

    private func picked(_ choices: [Choice]) -> Choice? { choices.first { values.has(row.path, $0.value) } }
    private func set(_ value: SettingValue) { SettingsDesk.shared.set(row.path, value, actions) }
}

extension Choice {
    var name: String { verbatim ? title : t(key: title) }
}

/// A row that leads somewhere.
struct GoRow: View {
    let title: String
    var hint: String?
    var value: String?
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            SettingLine(title: title, hint: hint, under: value != nil) {
                HStack(spacing: 6) {
                    if let value { ValueText(value) }
                    Chevron()
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement(children: .combine)
    }
}

/// What a setting has now, at the end of its row.
struct ValueText: View {
    let text: String
    init(_ text: String) { self.text = text }
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        Text(text).type(.label, digits: true).foregroundStyle(theme.text2)
            .lineLimit(size.isAccessibilitySize ? 3 : 2).truncationMode(.middle)
            .multilineTextAlignment(size.isAccessibilitySize ? .leading : .trailing)
            .frame(maxWidth: size.isAccessibilitySize ? .infinity : nil, alignment: size.isAccessibilitySize ? .leading : .trailing)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// One of many: a menu.
private struct ChoiceRow: View {
    let title: String
    let hint: String?
    let choices: [Choice]
    let picked: Choice?
    let pick: (String) -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Menu {
            ForEach(choices, id: \.value) { c in MenuChoice(c.name, on: c.value == picked?.value) { pick(c.value) } }
        } label: {
            SettingLine(title: title, hint: hint, under: true) {
                HStack(spacing: 6) {
                    ValueText(picked?.name ?? "—")
                    Icon("chevrons-up-down", size: 16).foregroundStyle(theme.text3)
                }
            }
            .foregroundStyle(theme.text)
            .contentShape(Rectangle())
        }
        .accessibilityLabel(title)
        .accessibilityValue(picked?.name ?? "")
        .accessibilityHint(hint ?? "")
    }
}

/// − 8 +, and a tap on the number to write it.
private struct NumberRow: View {
    let row: SettingsRow
    let value: Double
    let range: ClosedRange<Double>
    let step: Double
    let unit: String?
    let set: (Double) -> Void
    @State private var typing = false
    @Environment(\.theme) private var theme

    var body: some View {
        let title = t(key: row.title)
        let text = SettingText.number(value, unit: unit)
        SettingLine(title: title, hint: row.said) {
            HStack(spacing: 0) {
                button("minus", up: false)
                Button { typing = true } label: {
                    Text(text).type(.strong, digits: true).lineLimit(1).fixedSize().padding(.horizontal, 4)
                        .frame(minWidth: 46, minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
                button("plus", up: true)
            }
            .background(theme.control, in: shape)
            .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityValue(text)
        .accessibilityHint(row.said ?? "")
        .accessibilityAdjustableAction { move(up: $0 == .increment) }
        .accessibilityAction { typing = true }
        .sheet(isPresented: $typing) { NumberPanel(row: row, value: value, range: range, unit: unit) }
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 14, style: .continuous) }

    private func move(up: Bool) {
        let next = SettingText.step(value, by: step, up: up, range)
        if next != value { set(next) }
    }

    private func button(_ icon: String, up: Bool) -> some View {
        Button { move(up: up) } label: {
            Icon(icon, size: 19, grows: false).frame(width: 44, height: 44).contentShape(Rectangle())
                .opacity((up ? value < range.upperBound : value > range.lowerBound) ? 1 : 0.35)
        }
        .buttonStyle(PressStyle())
        .buttonRepeatBehavior(.enabled)
    }
}

private struct SliderRow: View {
    let row: SettingsRow
    let value: Double
    let range: ClosedRange<Double>
    let step: Double
    let set: (Double) -> Void
    @State private var now: Double
    @Environment(\.theme) private var theme

    init(row: SettingsRow, value: Double, range: ClosedRange<Double>, step: Double, set: @escaping (Double) -> Void) {
        (self.row, self.value, self.range, self.step, self.set) = (row, value, range, step, set)
        _now = State(initialValue: value)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ValueSlider(t(key: row.title), value: $now, range: range, step: step) { Format.percent($0) } done: {
                set((now * 100).rounded() / 100)
                if row.path == "sounds.volume" { Sounds.shared.preview(volume: now) }
            }
            if let hint = row.said { Text(hint).type(.caption).foregroundStyle(theme.text2) }
        }
        .onChange(of: value) { now = value }
    }
}

private struct RateRow: View {
    let row: SettingsRow
    let value: Double
    @State private var open = false

    var body: some View {
        GoRow(title: t(key: row.title), hint: row.said, value: SettingText.rate(value)) { open = true }
            .sheet(isPresented: $open) {
                RatePanel(title: t(key: row.title), value: value) { [path = row.path] new, store in
                    try await store.set(path, .number(new))
                }
            }
    }
}

/// The three quick limits.
private struct RatesRow: View {
    let row: SettingsRow
    let values: [Double]
    @State private var open: Slot?
    @Environment(\.theme) private var theme

    private struct Slot: Identifiable { var id: Int }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            SettingName(title: t(key: row.title), hint: row.said)
            FlowRow(spacing: 8) {
                ForEach(0..<max(3, values.count), id: \.self) { i in
                    let v = i < values.count ? values[i] : 0
                    Chip(v > 0 ? Format.speed(UInt64(v)) : t("Not set"), on: false) { open = Slot(id: i) }
                        .accessibilityHint(t(key: row.title))
                }
            }
        }
        .padding(.vertical, 4)
        .sheet(item: $open) { slot in
            RatePanel(title: t(key: row.title), value: slot.id < values.count ? values[slot.id] : 0, empty: t("Not set")) { [path = row.path, values] new, store in
                var all = values + Array(repeating: 0, count: max(0, 3 - values.count))
                all[slot.id] = new
                try await store.set(path, .list(all))
            }
        }
    }
}

private struct TextRow: View {
    let row: SettingsRow
    let value: String
    let placeholder: String
    let secret: Bool
    @State private var open = false

    var body: some View {
        GoRow(title: t(key: row.title), hint: row.said, value: value.isEmpty ? t("Not set") : secret ? "••••••" : value) { open = true }
            .sheet(isPresented: $open) { TextPanel(row: row, value: value, placeholder: placeholder, secret: secret) }
    }
}

private struct TagsRow: View {
    let row: SettingsRow
    let value: [String]
    let placeholder: String
    let secret: Bool
    @State private var open = false

    var body: some View {
        let some = value.isEmpty ? t("Nothing yet") : secret ? "\(value.count)" : value.count < 4 ? value.joined(separator: ", ") : value.prefix(3).joined(separator: ", ") + " +\(value.count - 3)"
        GoRow(title: t(key: row.title), hint: row.said, value: some) { open = true }
            .sheet(isPresented: $open) { TagsPanel(row: row, placeholder: placeholder, secret: secret) }
    }
}

private struct FolderSettingRow: View {
    let row: SettingsRow
    let value: String
    @State private var open = false
    @Environment(Actions.self) private var actions

    var body: some View {
        HStack(spacing: 4) {
            GoRow(title: t(key: row.title), hint: row.said, value: value.isEmpty ? t("Not set") : FolderTree.downloads.title(value)) { open = true }
            if !value.isEmpty, row.path != "downloads.defaultDir" {
                IconButton("x-circle", t("Clear") + ": " + t(key: row.title), kind: .bare, size: 19) { SettingsDesk.shared.set(row.path, .text(""), actions) }
            }
        }
        .sheet(isPresented: $open) {
            FolderPanel(title: t(key: row.title), now: value.isEmpty ? nil : value) { path in
                await actions.attempt { try await actions.store.set(row.path, .text(path)) }
            }
        }
    }
}

private struct LinkRow: View {
    let title: String
    let hint: String?
    let url: String
    @Environment(\.openURL) private var openURL
    @Environment(\.theme) private var theme

    var body: some View {
        Button { if let to = URL(string: url) { openURL(to) } } label: {
            SettingLine(title: title, hint: hint) { Icon("external", size: 19).foregroundStyle(theme.text3) }.contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isLink)
    }
}

/// A fact about Prism, read when the row appears.
private struct InfoRow: View {
    let title: String
    let hint: String?
    let info: SettingInfo
    @Environment(PrismStore.self) private var store
    @State private var value: String?

    var body: some View {
        SettingLine(title: title, hint: hint) { if let value { ValueText(value) } else { ProgressView().controlSize(.small) } }
            .accessibilityElement(children: .combine)
            .task {
                if info == .version { return value = AppFiles.shownVersion }
                // Right after the start the tools haven't told their versions yet.
                while !Task.isCancelled {
                    guard let core = store.core, let d = try? await core.diagnostics() else { return value = t("Unknown") }
                    value = ToolText.of(info == .ytdlp ? d.ytdlp : d.ffmpeg, known: d.toolsKnown)
                    if d.toolsKnown { return }
                    try? await Task.sleep(for: ToolText.wait)
                }
            }
    }
}

/// The version of yt-dlp or ffmpeg, in words.
nonisolated enum ToolText {
    /// After that the core is asked again.
    static let wait = Duration.seconds(5)

    /// "Not found" only when it was really looked for.
    static func of(_ version: String?, known: Bool) -> String { version ?? (known ? t("Not found") : t("Finding out…")) }
}

/// Things after each other that go on the next line when there is no room.
struct FlowRow: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let rows = place(proposal.width ?? .infinity, subviews)
        return CGSize(width: proposal.width ?? rows.map(\.max).max() ?? 0, height: rows.last.map { $0.y + $0.height } ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        for row in place(bounds.width, subviews) {
            for (i, x) in row.items { subviews[i].place(at: CGPoint(x: bounds.minX + x, y: bounds.minY + row.y), proposal: .init(width: min(bounds.width, subviews[i].sizeThatFits(.unspecified).width), height: nil)) }
        }
    }

    private struct Row { var y: CGFloat, height: CGFloat = 0, max: CGFloat = 0, items: [(Int, CGFloat)] = [] }

    private func place(_ width: CGFloat, _ subviews: Subviews) -> [Row] {
        var rows = [Row(y: 0)]
        for i in subviews.indices {
            let size = subviews[i].sizeThatFits(.unspecified)
            let w = min(size.width, width)
            if rows[rows.count - 1].max > 0, rows[rows.count - 1].max + spacing + w > width {
                let last = rows[rows.count - 1]
                rows.append(Row(y: last.y + last.height + spacing))
            }
            let x = rows[rows.count - 1].items.isEmpty ? 0 : rows[rows.count - 1].max + spacing
            rows[rows.count - 1].items.append((i, x))
            rows[rows.count - 1].max = x + w
            rows[rows.count - 1].height = max(rows[rows.count - 1].height, size.height)
        }
        return rows
    }
}
