import PrismCore
import PrismShared
import SwiftUI

/// How every sheet of Add ends: one button that says what it does.
struct StartButtons: View {
    var title = t("Download")
    var enabled = true
    /// What `WhenRow` says; without that row it is now.
    var at = Start.now
    var need = MobileNeed.nothing
    var size: UInt64?
    let go: (Start, MobileAnswer) async -> Void
    @Environment(PrismStore.self) private var store

    var body: some View {
        // What doesn't start now has nothing to do with mobile data yet.
        MobileButtons(title: at == .now ? title : WhenRow.words(at, store), icon: at == .now ? "download" : "clock", need: at == .now ? need : .nothing, size: size) { await go(at, $0) }
            .disabled(!enabled)
    }
}

/// When it starts: now, later by hand, or with a queue.
struct WhenRow: View {
    @Binding var at: Start
    @Environment(PrismStore.self) private var store

    static func words(_ at: Start, _ store: PrismStore) -> String {
        switch at {
        case .now: t("Now")
        case .later: t("Download later")
        case .queue(let id): t("Add to {queue}", ["queue": store.queues.first { $0.id == id }.map { displayName($0.name) } ?? ""])
        }
    }

    var body: some View {
        let all = [Start.now, .later] + store.openQueues.sorted { $0.position < $1.position }.map { .queue(id: $0.id) }
        Menu {
            ForEach(all, id: \.self) { s in MenuChoice(Self.words(s, store), on: at == s) { at = s } }
        } label: {
            ValueFace(title: t("Starts"), value: Self.words(at, store), icon: "clock", end: "chevrons-up-down")
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityLabel(t("Starts") + ": " + Self.words(at, store))
        .accessibilityIdentifier("add.when")
    }
}

extension View {
    /// Says above this when `need` bytes don't fit into the phone, and leads to where room can be made.
    func warnsAboutSpace(_ need: UInt64?) -> some View { modifier(SpaceWarning(need: need)) }
}

private struct SpaceWarning: ViewModifier {
    let need: UInt64?
    @State private var free: UInt64?
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav

    /// Straight in the stack around it.
    @ViewBuilder func body(content: Content) -> some View {
        if let need, let free, need > free {
            Note(icon: "warning", tone: .danger, text: t("It doesn't fit: {size} is needed and {free} is free.", ["size": Format.bytes(need), "free": Format.bytes(free)]))
            ActionButton(t("Free up space"), icon: "hard-drive", kind: .secondary, small: true) {
                nav.closed()
                nav.push(.screen("storage"))
            }
        }
        content.task(id: need) { free = try? await store.run { $0.freeSpace() } }
    }
}

/// Where it goes; nil: where the settings say.
struct FolderRow: View {
    @Binding var folder: String?
    /// What it is without a choice, for people.
    let usual: String
    @State private var picking = false
    @Environment(\.theme) private var theme

    var body: some View {
        ValueRow(title: t("Save to"), value: folder.map { FolderTree.downloads.title($0) } ?? usual, icon: "folder") { picking = true }
            .sheet(isPresented: $picking) {
                FolderPanel(title: t("Save to"), now: folder) { path in
                    folder = path
                    return true
                }
            }
    }
}

/// A setting with its value and an arrow.
struct ValueRow: View {
    let title: String
    let value: String
    var icon: String?
    let action: () -> Void

    var body: some View {
        Button(action: action) { ValueFace(title: title, value: value, icon: icon) }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
    }
}

/// What such a row looks like; `end`: instead of the arrow.
private struct ValueFace: View {
    let title: String
    let value: String
    var icon: String?
    var end: String?
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 12) {
            if let icon { Icon(icon, size: 20).foregroundStyle(theme.text2) }
            VStack(alignment: .leading, spacing: 1) {
                Text(title).type(.caption).foregroundStyle(theme.text2)
                Text(value).type(.body).foregroundStyle(theme.text).lineLimit(2).truncationMode(.middle)
            }
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
            if let end { Icon(end, size: 18).foregroundStyle(theme.text3) } else { Chevron() }
        }
        // A value of two lines must not touch the lines around the row.
        .padding(.vertical, 6)
        .frame(minHeight: 52)
        .contentShape(Rectangle())
    }
}

/// The line between rows of a card: from where their texts begin.
struct RowLine: View {
    var body: some View { InsetLine(from: 32) }
}

/// A switch with a second line.
struct SwitchRow: View {
    let title: String
    var detail: String?
    var icon: String?
    @Binding var on: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        Toggle(isOn: $on) {
            HStack(spacing: 12) {
                if let icon { Icon(icon, size: 20).foregroundStyle(theme.text2) }
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).type(.body)
                    if let detail { Text(detail).type(.caption).foregroundStyle(theme.text2) }
                }
            }
        }
        .toggleStyle(.prism)
        .padding(.vertical, detail == nil ? 0 : 10)
        .frame(minHeight: 52)
    }
}

/// What is offered under a heading that opens. Its parts stand in the stack around it: a stack in a
/// stack in a stack is measured many times over.
struct Fold<Content: View>: View {
    let title: String
    /// Bytes that have to fit into the phone; the warning stands over the heading.
    var need: UInt64?
    @Binding var open: Bool
    @ViewBuilder let content: Content
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.reveal) private var reveal

    var body: some View {
        SwiftUI.Group {
            Button { withAnimation(Moves.change(calm)) { open.toggle() } } label: {
                HStack {
                    Text(title).type(.strong)
                    Spacer(minLength: 0)
                    Icon("chevron-down", size: 18).foregroundStyle(theme.text2).rotationEffect(.degrees(open ? 180 : 0))
                }
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityAddTraits(open ? .isSelected : [])
            .warnsAboutSpace(need)
            .id(title)
            .onChange(of: open) {
                guard open else { return }
                Task {
                    // The sheet grows first; what still doesn't fit is scrolled into sight.
                    try? await Task.sleep(for: .milliseconds(350))
                    if open { reveal(title) }
                }
            }
            if open { content }
        }
    }
}

/// A line of a list with a mark.
struct PickRow<Leading: View>: View {
    let title: String
    var detail: String = ""
    let on: Bool
    @ViewBuilder let leading: Leading
    let toggle: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: toggle) {
            HStack(spacing: 12) {
                CheckMark(on: on)
                leading
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).type(.label).lineLimit(2).truncationMode(.middle)
                    if !detail.isEmpty { Text(detail).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(2) }
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(minHeight: 56)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement()
        .accessibilityLabel(Format.line(title, detail.isEmpty ? nil : detail))
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }
}

/// A list that can be very long (all videos of a channel, all files of a site): a part of it, and more
/// when somebody asks. What is picked counts for all of it, not only for what is shown.
struct LongList<Item, ID: Hashable, Row: View>: View {
    let items: [Item]
    let id: KeyPath<Item, ID>
    @ViewBuilder let row: (Item) -> Row
    @State private var most = Self.part
    static var part: Int { 100 }

    init(_ items: [Item], id: KeyPath<Item, ID>, @ViewBuilder row: @escaping (Item) -> Row) {
        self.items = items
        self.id = id
        self.row = row
    }

    var body: some View {
        LazyVStack(spacing: 0) {
            ForEach(items.prefix(most), id: id) { row($0) }
            if items.count > most {
                ActionButton(t("Show more"), icon: "chevron-down", kind: .ghost, small: true) { most += Self.part * 2 }
                    .accessibilityIdentifier("list.more")
                    .padding(.vertical, 8)
            }
        }
    }
}

/// "12 of 40 · 1.2 GB" with everything or nothing at once.
struct PickedLine: View {
    let picked: Int
    let of: Int
    var size: UInt64?
    let all: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        HStack {
            Text(Format.line(t("Selected {count} of {total}", ["count": picked, "total": of]), size.flatMap { $0 > 0 ? Format.bytes($0) : nil }))
                .type(.caption, digits: true).foregroundStyle(theme.text2)
            Spacer(minLength: 8)
            ActionButton(picked == of ? t("Select none") : t("Select all"), kind: .ghost, small: true) { all() }
        }
    }
}

/// What every sheet of Add needs from the app around it, so its model can work by itself.
extension PrismStore {
    func ready() throws -> Core {
        guard let core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
        return core
    }
}

extension Actions {
    /// Something was added. The slip over the bar says it (`Slip`), as wherever else a download
    /// begins; here only when the core had nothing to add.
    func added(_ count: Int = 1) {
        if count == 0 { notices.say(t("Already in your list"), icon: "info", tone: .info) }
    }
}
