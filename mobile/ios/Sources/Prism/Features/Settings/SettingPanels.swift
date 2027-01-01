import PrismCore
import PrismShared
import SwiftUI

/// Writing a setting: a field and Save. What the core refuses is said under the field, and the
/// panel stays open.
struct TextPanel: View {
    let row: SettingsRow
    let value: String
    let placeholder: String
    let secret: Bool
    @State private var text: String
    @State private var problem: Problem?
    @Environment(PrismStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    init(row: SettingsRow, value: String, placeholder: String, secret: Bool) {
        (self.row, self.value, self.placeholder, self.secret) = (row, value, placeholder, secret)
        _text = State(initialValue: value)
    }

    var body: some View {
        Panel(t(key: row.title), keep: text != value) {
            if let hint = row.said { Text(hint).type(.body).foregroundStyle(theme.text2) }
            Field(
                t(key: row.title), prompt: placeholder, text: $text, problem: problem.map { t($0.text) }, plain: row.path != "send.alias", secret: secret,
                keyboard: Self.address.contains(row.path) ? .URL : .default
            ) { Task { await save() } }
            .onChange(of: text) { problem = nil }
        } footer: {
            ActionButton(t("Save"), wide: true) { await save() }
        }
    }

    private static let address: Set = ["proxy.address", "huggingFace.endpoint", "mobile.browser.home", "mobile.browser.customSearch"]

    private func save() async {
        do {
            try await store.set(row.path, .text(secret ? text : text.trimmingCharacters(in: .whitespacesAndNewlines)))
            dismiss.forSure()
        } catch { problem = Problem(error) }
    }
}

struct NumberPanel: View {
    let row: SettingsRow
    let value: Double
    let range: ClosedRange<Double>
    let unit: String?
    @State private var text: String
    @State private var problem: String?
    @Environment(PrismStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    init(row: SettingsRow, value: Double, range: ClosedRange<Double>, unit: String?) {
        (self.row, self.value, self.range, self.unit) = (row, value, range, unit)
        _text = State(initialValue: SettingText.number(value, unit: nil))
    }

    var body: some View {
        Panel(t(key: row.title), keep: SettingText.parse(text) != value) {
            if let hint = row.said { Text(hint).type(.body).foregroundStyle(theme.text2) }
            HStack(spacing: 12) {
                Field(t(key: row.title), text: $text, problem: problem, plain: true, keyboard: .numberPad) { Task { await save() } }
                    .onChange(of: text) { problem = nil }
                if let unit, !unit.isEmpty { Text(unit).type(.body).foregroundStyle(theme.text2) }
            }
            Text(between).type(.caption).foregroundStyle(theme.text2)
        } footer: {
            ActionButton(t("Save"), wide: true) { await save() }
        }
    }

    private var between: String { t("Enter a number from {min} to {max}.", ["min": SettingText.number(range.lowerBound, unit: unit), "max": SettingText.number(range.upperBound, unit: unit)]) }

    private func save() async {
        guard let v = SettingText.parse(text), range.contains(v.rounded()) else { return problem = between }
        do {
            try await store.set(row.path, .number(v.rounded()))
            dismiss.forSure()
        } catch { problem = Problem(error).map { t($0.text) } }
    }
}

/// A speed: a number and its unit. Empty or 0 is none.
struct RatePanel: View {
    let title: String
    let value: Double
    var empty: String
    let save: (Double, PrismStore) async throws -> Void
    @State private var text: String
    @State private var mega: Bool
    @State private var problem: String?
    @Environment(PrismStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    init(title: String, value: Double, empty: String = t("No limit"), save: @escaping (Double, PrismStore) async throws -> Void) {
        (self.title, self.value, self.empty, self.save) = (title, value, empty, save)
        let mega = value == 0 || value >= 1_048_576
        _mega = State(initialValue: mega)
        let n = value / (mega ? 1_048_576 : 1024)
        _text = State(initialValue: value == 0 ? "" : SettingText.number((n * 100).rounded() / 100, unit: nil))
    }

    /// nil: what is written isn't a number.
    private var typed: Double? {
        if text.trimmingCharacters(in: .whitespaces).isEmpty { return 0 }
        return SettingText.parse(text).map { ($0 * (mega ? 1_048_576 : 1024)).rounded() }
    }

    var body: some View {
        Panel(title) {
            Field(title, prompt: empty, text: $text, problem: problem, plain: true, keyboard: .decimalPad) { Task { await done(typed) } }
                .onChange(of: text) { problem = nil }
            Segments(t("Unit"), [.init(false, "KB/s"), .init(true, "MB/s")], value: $mega)
            FlowRow {
                ForEach([1.0, 2, 5, 10, 20], id: \.self) { n in
                    Chip(Format.speed(UInt64(n * 1_048_576)), on: typed == n * 1_048_576) {
                        mega = true
                        text = SettingText.number(n, unit: nil)
                    }
                }
            }
        } footer: {
            VStack(spacing: 8) {
                ActionButton(t("Save"), wide: true) { await done(typed) }
                if value > 0 { ActionButton(empty, kind: .ghost, wide: true) { await done(0) } }
            }
        }
    }

    private func done(_ new: Double?) async {
        // 1 TB/s: more isn't a limit, and it stays a number the core can take.
        guard let new, new <= 1_099_511_627_776 else { return problem = t("Type a number, like 2.5.") }
        do {
            try await save(new, store)
            dismiss.forSure()
        } catch { problem = Problem(error).map { t($0.text) } }
    }
}

/// A list of words, addresses or passwords. Every change is written at once.
struct TagsPanel: View {
    let row: SettingsRow
    let placeholder: String
    let secret: Bool
    @State private var text = ""
    @State private var shown = false
    @State private var problem: String?
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        let all = SettingsDesk.shared.values(store.settings).texts(row.path)
        Panel(t(key: row.title), height: all.count > 6 ? .tall : .half, keep: !text.isEmpty) {
            if let hint = row.said { Text(hint).type(.body).foregroundStyle(theme.text2) }
            HStack(alignment: .top, spacing: 8) {
                Field(t(key: row.title), prompt: placeholder, text: $text, problem: problem, plain: true) { Task { await add(all) } }
                    .onChange(of: text) { problem = nil }
                IconButton("plus", t("Add")) { await add(all) }.padding(.top, 3).disabled(text.isEmpty)
            }
            if secret, !all.isEmpty {
                ActionButton(shown ? t("Hide passwords") : t("Show passwords"), icon: shown ? "eye-off" : "eye", kind: .ghost, small: true) { shown.toggle() }
            }
            if all.isEmpty {
                Text(t("Nothing yet")).type(.body).foregroundStyle(theme.text2).padding(.vertical, 8)
            } else if secret {
                VStack(spacing: 0) {
                    ForEach(Array(all.enumerated()), id: \.offset) { i, one in
                        if i > 0 { Hairline() }
                        HStack(spacing: 4) {
                            Text(shown ? one : "••••••").type(.body).lineLimit(2).frame(maxWidth: .infinity, alignment: .leading)
                            if i > 0 { IconButton("arrow-up", t("Move up"), kind: .bare, size: 19) { await write(moved(all, i)) } }
                            IconButton("close", t("Remove"), kind: .bare, size: 19) { await write(without(all, i)) }
                        }
                        .frame(minHeight: 48)
                    }
                }
            } else {
                FlowRow {
                    ForEach(Array(all.enumerated()), id: \.element) { i, one in
                        Tag(text: one) { await write(without(all, i)) }
                    }
                }
            }
        }
    }

    private func moved(_ all: [String], _ i: Int) -> [String] {
        var all = all
        all.swapAt(i, i - 1)
        return all
    }

    private func without(_ all: [String], _ i: Int) -> [String] {
        var all = all
        all.remove(at: i)
        return all
    }

    private func add(_ all: [String]) async {
        let new = SettingText.entries(text, secret: secret).filter { !all.contains($0) }
        guard !new.isEmpty else { return text = "" }
        if await write(all + new) { text = "" }
    }

    @discardableResult
    private func write(_ all: [String]) async -> Bool {
        do {
            try await store.set(row.path, .list(all))
            return true
        } catch {
            problem = Problem(error).map { t($0.text) }
            return false
        }
    }
}

/// A word with a cross.
struct Tag: View {
    let text: String
    let remove: () async -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        OnceButton(action: remove) { _ in
            HStack(spacing: 6) {
                Text(text).type(.label).lineLimit(1).truncationMode(.middle)
                Icon("close", size: 15).foregroundStyle(theme.text3)
            }
            .padding(.leading, 13)
            .padding(.trailing, 10)
            .frame(minHeight: 44)
            .background(theme.control, in: shape)
            .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
            .contentShape(shape)
        }
        .accessibilityLabel(text)
        .accessibilityHint(t("Remove"))
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 14, style: .continuous) }
}
