import PrismCore
import PrismShared
import SwiftUI

/// The rows of a list as they stand, for picking several with one finger.
final class RowOrder {
    var ids: [String] = []
}

/// A download in the list. What changes with every byte is read by the small views in it (`RowFacts`,
/// `RowBar`, `SpokenRow`), so progress draws only the numbers and the bar again and lays nothing out.
/// Equal rows aren't made again when another one of the list changes.
struct DownloadRow: View, Equatable {
    @Held var item: Item
    let missing: Bool
    /// Its place in the card.
    var first = true
    var last = true
    let order: RowOrder
    let job: (ItemJob.Kind, [Item]) -> Void

    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(Home.self) private var home
    @Environment(\.theme) private var theme
    @Environment(\.room) private var room
    @Environment(\.dynamicTypeSize) private var letters
    /// The finger that holds the row. Also when the system takes the touch away, which ends no gesture.
    @GestureState private var down = false

    nonisolated static func == (a: Self, b: Self) -> Bool {
        a.missing == b.missing && a.first == b.first && a.last == b.last && a.order === b.order && a._item == b._item
    }

    var body: some View {
        let picked = home.picking && home.picked.contains(item.id)
        HStack(spacing: 6) {
            Button { tap() } label: { face(picked) }
                .buttonStyle(PressStyle(scale: 0.99))
                .accessibilityElement()
                .modifier(SpokenRow(item: item, missing: missing))
                .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
                .accessibilityHint(home.picking ? t("Selects the download") : "")
                .accessibilityAction(named: item.trashed ? t("Restore") : t("Select")) {
                    if item.trashed { Task { await actions.restore([item.id]) } } else { home.start(picking: item.id) }
                }
                .accessibilityAction(named: t("Delete")) { Task { await actions.remove([item], job: job) } }
                .accessibilityIdentifier("item.\(item.id)")
                .simultaneousGesture(sweep)
            if !home.laid { end.allowsHitTesting(!home.picking) }
        }
        .padding(EdgeInsets(top: tight ? 1 : 3, leading: 14, bottom: tight ? 1 : 3, trailing: home.laid ? 14 : 6))
        .frame(minHeight: tight ? 54 : 66)
        .measured()
        .surface(.card)
        .modifier(CardRow(first: first, last: last, on: lit(picked), line: tight ? 62 : 70))
        .animation(.easeOut(duration: 0.4), value: Slip.shared.fresh.contains(item.id))
        .background(RowPlace(id: item.id))
        .onChange(of: down) { _, on in if !on { home.lifted() } }
    }

    private func lit(_ picked: Bool) -> Bool {
        if home.picking { return picked }
        // It has just begun: for a moment it can be seen where.
        return Slip.shared.fresh.contains(item.id) || room.kind == .wide && nav.picked == item.id
    }

    private func tap() {
        // Whoever holds a row wants to pick it, never its detail.
        if Finger.held { return home.stayed(on: item.id, among: order.ids) }
        if home.picking { return home.toggle(item.id) }
        // Everywhere the same: what is finished opens or plays, anything else shows its detail.
        if item.status == .completed, !item.trashed, !missing, !item.needsUser { actions.opening(item) } else { nav.show(item: item.id) }
    }

    private func face(_ picked: Bool) -> some View {
        FaceLayout {
            if home.laid { CheckMark(on: picked).leads().transition(.opacity) }
            Thumbnail(item, width: tight ? 36 : 44, height: tight ? 36 : 44).saturation(missing ? 0.2 : 1).opacity(missing ? 0.55 : 1)
                // Until the finger is up nothing may take more room.
                .overlay { if home.still, picked { CheckMark(on: true) } }
                .leads()
            // Beside a button with words one line would leave only the ends of a name.
            Text(item.title).type(.strong).lineLimit(large || asks && beside && !home.laid ? 2 : 1).truncationMode(.middle)
            about.type(.caption, digits: true).foregroundStyle(color).contentTransition(.identity)
            if let note = archive { Text(note.text).type(.caption).foregroundStyle(theme.tone(note.tone)).lineLimit(2) }
            if bar { RowBar(item: item) }
            if asks, !home.laid, !beside { RepairButton(item: item, job: job).padding(.top, 6).allowsHitTesting(!home.picking) }
        }
        .multilineTextAlignment(.leading)
        .padding(.vertical, tight ? 4 : 8)
        .contentShape(Rectangle())
    }

    /// Settings › Appearance › Row density.
    private var tight: Bool { store.settings?.compactRows == true }

    /// The one thing at the end: what solves it, pause or go on, and "…" of what is done.
    @ViewBuilder private var end: some View {
        if asks {
            if beside { RepairButton(item: item, job: job).padding(.trailing, 8) }
        } else if item.status == .completed || item.trashed {
            Menu { ItemMenu(item: item, missing: missing, job: job) } label: { IconPlate(icon: "more", kind: .bare).foregroundStyle(theme.text2) }
                .accessibilityLabel(t("Options: {name}", ["name": item.title]))
                .accessibilityIdentifier("item.\(item.id).more")
        } else {
            MainActionButton(item: item)
        }
    }

    private var asks: Bool { !missing && item.needsUser }
    private var large: Bool { letters.isAccessibilitySize }
    /// Its button has room beside the name; a long one goes under it.
    private var beside: Bool { !large && letters < .xxLarge && item.wants(store).title.count <= (room.kind == .narrow ? 16 : 32) }

    private var bar: Bool { item.status != .completed && item.status != .failed && !item.trashed }

    private var color: Color { item.status == .failed ? theme.danger : missing ? theme.warning : theme.text2 }

    @ViewBuilder private var about: some View {
        if missing {
            Text(Format.line(t("File missing"), item.size.map { Format.bytes($0) })).lineLimit(2)
        } else if item.status == .completed {
            Text(item.line(nil)).lineLimit(large ? 3 : 1)
        } else {
            RowFacts(item: item)
        }
    }

    private var archive: (text: String, tone: Tone)? { missing ? nil : item.archiveNote }

    /// Holding begins to pick; the finger then goes on over the other rows.
    private var sweep: some Gesture {
        LongPressGesture(minimumDuration: Finger.hold, maximumDistance: 8)
            .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
            .updating($down) { state, on, _ in if case .second(true, _) = state { on = true } }
            .onChanged { state in
                guard case .second(true, let drag) = state else { return }
                home.hold(item.id, among: order.ids)
                if let drag { home.sweep(from: drag.startLocation.y, to: drag.location.y, row: RowPlaces.shared.row) }
            }
            .onEnded { _ in home.lifted() }
    }
}

/// The face of a row: what stands at its beginning (`.leads()`), and beside it lines of text from one
/// edge, as wide as there is room. What a stack in a stack would do, only that every part is measured once.
nonisolated struct FaceLayout: Layout {
    var gap: CGFloat = 12
    var line: CGFloat = 2

    fileprivate struct Leads: LayoutValueKey { static let defaultValue = false }

    /// The parts for one width.
    struct Known {
        var width: CGFloat?
        var sizes: [CGSize] = []
        var lead: CGFloat = 0
        var texts: CGFloat = 0
        var height: CGFloat = 0
    }

    func makeCache(subviews _: Subviews) -> Known { Known() }
    func updateCache(_ known: inout Known, subviews _: Subviews) { known = Known() }

    private func measure(_ width: CGFloat, _ parts: Subviews, _ known: inout Known) {
        guard known.width != width else { return }
        known = Known()
        known.width = width
        known.sizes = parts.map { $0[Leads.self] ? $0.sizeThatFits(.unspecified) : .zero }
        var high: CGFloat = 0
        for (i, p) in parts.enumerated() where p[Leads.self] {
            known.lead += known.sizes[i].width + gap
            high = max(high, known.sizes[i].height)
        }
        let room = max(0, width - known.lead)
        for (i, p) in parts.enumerated() where !p[Leads.self] {
            known.sizes[i] = p.sizeThatFits(ProposedViewSize(width: room, height: nil))
            known.texts += known.sizes[i].height + (known.texts > 0 ? line : 0)
        }
        known.height = max(high, known.texts)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache known: inout Known) -> CGSize {
        // Asked only how far it can stretch: that needs no text.
        let width = proposal.width ?? 320
        guard width.isFinite, width > 0 else { return CGSize(width: width, height: known.height) }
        measure(width, subviews, &known)
        return CGSize(width: width, height: known.height)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache known: inout Known) {
        measure(bounds.width, subviews, &known)
        var x = bounds.minX, y = bounds.midY - known.texts / 2
        for (i, p) in subviews.enumerated() {
            let size = known.sizes[i]
            if p[Leads.self] {
                p.place(at: CGPoint(x: x, y: bounds.midY - size.height / 2), proposal: ProposedViewSize(size))
                x += size.width + gap
            } else {
                p.place(at: CGPoint(x: bounds.minX + known.lead, y: y), proposal: ProposedViewSize(width: max(0, bounds.width - known.lead), height: size.height))
                y += size.height + line
            }
        }
    }
}

private extension View {
    func leads() -> some View { layoutValue(key: FaceLayout.Leads.self, value: true) }
}

/// How it goes with a download, in its row. While it runs it is one line whose place never changes: the
/// numbers lie over it, so new ones move nothing and nothing around them is measured again.
struct RowFacts: View {
    @Held var item: Item
    @Environment(PrismStore.self) private var store
    @Environment(\.isShown) private var shown

    var body: some View {
        let p = store.live(item.id).progress(shown)
        if item.status.isActive, item.hold == nil {
            Text(verbatim: " ").lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                .overlay(alignment: .leading) {
                    if let p, p.counts { Counting(progress: p) { FactsLine(item: item, progress: p, now: $0) } } else { FactsLine(item: item, progress: p) }
                }
        } else {
            FactsLine(item: item, progress: p)
        }
    }
}

/// The bar of a download that isn't done, once there is something to show.
struct RowBar: View {
    @Held var item: Item
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme
    @Environment(\.isShown) private var shown

    var body: some View {
        let p = store.live(item.id).progress(shown)
        if let f = item.fraction(p), f > 0 { ProgressBeam(fraction: f, color: theme.tone(item.look(p).tone)).padding(.top, 5) }
    }
}

/// The whole row in one sentence.
struct SpokenRow: ViewModifier {
    @Held var item: Item
    var missing = false
    @Environment(PrismStore.self) private var store
    @Environment(\.isShown) private var shown

    func body(content: Content) -> some View {
        let what = missing ? "\(item.title), \(t("File missing"))" : item.spoken(store.live(item.id).progress(shown))
        content.accessibilityLabel([what, missing ? nil : item.archiveNote?.text].compactMap { $0 }.joined(separator: ", "))
    }
}

/// Where the rows on the screen are; only for the finger that picks them, so nothing is drawn for it.
final class RowPlaces {
    static let shared = RowPlaces()
    private var rows: [String: ClosedRange<CGFloat>] = [:]

    func put(_ id: String, _ frame: CGRect?) { rows[id] = frame.map { $0.minY...max($0.minY, $0.maxY) } }
    func row(at y: CGFloat) -> String? { rows.first { $0.value.contains(y) }?.key }
}

private struct RowPlace: View {
    let id: String
    var body: some View {
        Color.clear
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { RowPlaces.shared.put(id, $0) }
            .onDisappear { RowPlaces.shared.put(id, nil) }
    }
}

extension Item {
    /// What happens with a finished archive.
    nonisolated var archiveNote: (text: String, tone: Tone)? {
        guard status == .completed, let a = archive else { return nil }
        return switch a.state {
        case .extracting: (t("Extracting…"), .accent)
        case .extracted: (a.deleted ? t("Extracted, archive deleted") : t("Extracted"), .success)
        case .needsPassword: (t("Needs a password"), .warning)
        case .waiting: (t("Waiting for the other parts"), .neutral)
        case .failed: (a.problem.map { t($0) } ?? t("Couldn’t extract the archive"), .danger)
        }
    }

    /// The address a person would open: the video's page, else the file itself.
    nonisolated var pageURL: String { media?.pageUrl ?? url }

    nonisolated var file: URL { URL(fileURLWithPath: path) }

    /// It was begun in a private tab.
    nonisolated var fromPrivateTab: Bool { self.private }

    /// It has an address to copy, change or download from again.
    nonisolated var hasAddress: Bool { kind != .received && !url.isEmpty }
}

/// A plain row of a download, for screens that only list some.
struct ItemRow: View {
    @Held var item: Item
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 12) {
            Button { nav.show(item: item.id) } label: {
                FaceLayout {
                    Thumbnail(item).leads()
                    Text(item.title).type(.strong).lineLimit(2).truncationMode(.middle)
                    RowFacts(item: item).type(.caption, digits: true).foregroundStyle(item.status == .failed ? theme.danger : theme.text2)
                    if item.status != .completed, item.status != .failed { RowBar(item: item) }
                }
                .multilineTextAlignment(.leading)
                .padding(.vertical, 8)
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityElement()
            .modifier(SpokenRow(item: item))
            .accessibilityAddTraits(.isButton)
            .accessibilityIdentifier("item.\(item.id)")
            MainActionButton(item: item)
        }
        .frame(minHeight: 64)
    }
}
