import PrismCore
import PrismShared
import SwiftUI

/// The Downloads screen under its name: the prism, and in cards what needs the user, what waits and what
/// was finished last. A `List`, so rows can be swiped as everywhere on iOS.
struct HomeList<HeroView: View>: View {
    /// The header and the prism stand over the list; on a phone on its side they are beside it.
    let top: Bool
    let stage: HeroStage
    @Binding var away: Bool
    @Binding var job: ItemJob?
    @ViewBuilder let hero: () -> HeroView

    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Home.self) private var home
    @Environment(\.room) private var room
    @Environment(\.calm) private var calm
    @State private var width: CGFloat = 0
    /// The prism has begun to go under the header.
    @State private var under = false
    /// Where the header is on the screen.
    @State private var header = CGRect.zero
    @State private var still = Still()
    @State private var order = RowOrder()

    /// The rows as they were when a finger began to pick: until it is up they stay so.
    private final class Still { var parts = HomeParts([]) }

    var body: some View {
        let parts = parts
        let rows = parts.rows
        ScrollViewReader { scroll in
            list(parts, rows)
                .onChange(of: home.tops) { withAnimation(Moves.change(calm)) { scroll.scrollTo(ListTop.id, anchor: .top) } }
                .onChange(of: home.wanted, initial: true) { _, id in if let id, nav.paths[.downloads]?.isEmpty != false { show(id, scroll) } }
        }
    }

    private var parts: HomeParts {
        if home.sweeping { return still.parts }
        let now = HomeParts(store.listed, beams: Set(stage.beams.map(\.id)))
        still.parts = now
        return now
    }

    /// A new row has to be in the list before it can be scrolled to, and a row that is out of sight
    /// isn't made yet: so twice. What isn't here is in the list of all downloads.
    private func show(_ id: String, _ scroll: ScrollViewProxy) {
        Task {
            try? await Task.sleep(for: .milliseconds(80))
            let beam = stage.beams.contains { $0.id == id }
            guard beam || HomeParts(store.listed).rows.contains(where: { $0.id == id }) else {
                // It keeps `wanted`.
                return nav.push(.downloads(search: false))
            }
            for wait in [0, 270] {
                try? await Task.sleep(for: .milliseconds(wait))
                withAnimation(Moves.change(calm)) { scroll.scrollTo(beam ? ListTop.id : id, anchor: .center) }
            }
            if home.wanted == id { home.wanted = nil }
        }
    }

    private func list(_ parts: HomeParts, _ rows: [Item]) -> some View {
        let side = ListRow.side(width, room)
        order.ids = rows.map(\.id)
        let cards = HomeCards.shown(store, home)
        return List {
            ListTop(header: top)
            if top {
                hero()
                    .onGeometryChange(for: Bool.self) { $0.frame(in: .global).maxY < 170 } action: { away = $0 }
                    .onGeometryChange(for: Bool.self) { [edge = header.maxY] in $0.frame(in: .global).minY < edge - 4 } action: { under = $0 }
                    .onDisappear { away = true }
                    .plainRow(0)
            }
            HomeCards().plainRow(side)
            if store.listed.isEmpty, store.shares.isEmpty { Beginnings().plainRow(side) }
            ForEach(HomeParts.Part.allCases, id: \.self) { part in
                let here = parts[part], wait = part == .needs ? parts.wifi : [], whole = parts.whole[part]
                if !here.isEmpty || !wait.isEmpty {
                    name(part, parts.heading).plainRow(side)
                    if !wait.isEmpty { WifiRow(items: wait, last: here.isEmpty && whole == nil).plainRow(side).id("wifi.all") }
                    ForEach(here, id: \.id) { item in
                        DownloadRow(
                            item: item, missing: home.missing.contains(item.id), first: item.id == here.first?.id && wait.isEmpty, last: item.id == here.last?.id && whole == nil,
                            order: order
                        ) { job = ItemJob($0, $1) }
                        .equatable()
                        .plainRow(side)
                        .swipes(item, $job)
                    }
                    if let whole { WholeRow(count: whole) { home.openAll(nav, filter: .unfinished) }.plainRow(side).id("whole.\(part.rawValue)") }
                }
            }
            // Only the trash is left, or what isn't among the last ones: the way to it stays.
            if !store.listed.isEmpty, parts.recent.isEmpty {
                ActionButton(t("All downloads"), kind: .ghost, small: true) { home.openAll(nav) }.frame(maxWidth: .infinity).padding(.top, 14).plainRow(side)
            }
            ListEnd()
        }
        .downloadList(width: $width)
        .onChange(of: Home.Order(lens: home.lens, open: [home.picking], beams: stage.beams.map(\.id), rows: cards + rows.map(\.id))) { old, new in
            if new.moved(from: old) { home.moved() }
        }
        .overlay(alignment: .top) { ListVeil(height: header.height + 20, on: top && under) }
        .pinnedHeader {
            if top {
                ListHeader(rows: rows.map(\.id), folded: away).frame(maxWidth: 760).frame(maxWidth: .infinity)
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { header = $0 }
            }
        }
        // A card over the rows moves them too.
        .animation(Moves.change(calm), value: cards + rows.map(\.id))
        .animation(Moves.change(calm), value: home.laid)
    }

    @ViewBuilder private func name(_ part: HomeParts.Part, _ heading: HomeParts.Heading) -> some View {
        switch part {
        case .running: SectionHeader(t("Downloading"))
        case .needs: SectionHeader(t("Needs you"))
        case .waiting: SectionHeader(heading.title)
        case .recent:
            SectionHeader(t("Recently downloaded")) {
                Button { home.openAll(nav) } label: {
                    Text(t("All")).type(.label).fontWeight(.semibold).lineLimit(1).fixedSize().frame(minWidth: 44, minHeight: 44, alignment: .trailing).contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
                .modifier(Tinted())
                .padding(.vertical, -10)
                .accessibilityLabel(t("All downloads"))
                .accessibilityIdentifier("home.all")
            }
        }
    }
}

/// The way to the rest of a part that has too many rows for this screen.
private struct WholeRow: View {
    let count: Int
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack {
                Text(t("All {count}", ["count": count])).type(.label).fontWeight(.semibold)
                Spacer(minLength: 0)
                Chevron()
            }
            .frame(minHeight: 50)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .modifier(Tinted())
        .padding(.horizontal, 14)
        .surface(.card)
        .modifier(CardRow(first: false, last: true))
        .accessibilityIdentifier("home.whole")
    }
}

/// Several downloads wait for Wi-Fi: one yes for all of them.
private struct WifiRow: View {
    let items: [Item]
    let last: Bool
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        let button = ActionButton(store.onlyWifi ? t("Settings") : t("Download now"), kind: .secondary, small: true) { await actions.overMobileData(items.map(\.id), nav: nav) }
            .fixedSize().accessibilityIdentifier("wifi.all")
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 12) {
                IconTile("wifi", side: 44)
                VStack(alignment: .leading, spacing: 2) {
                    Text(t("Waiting for Wi-Fi")).type(.strong)
                    Text(Format.line(t("{count} downloads", ["count": items.count]), items.totalSize)).type(.caption, digits: true).foregroundStyle(theme.text2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if !letters.isAccessibilitySize { button }
            }
            if letters.isAccessibilitySize { button }
        }
        .padding(.vertical, 7)
        .frame(minHeight: 66)
        .padding(.leading, 14)
        .padding(.trailing, 14)
        .surface(.card)
        .modifier(CardRow(first: true, last: last))
    }
}

private struct Tinted: ViewModifier {
    @Environment(\.theme) private var theme
    func body(content: Content) -> some View { content.foregroundStyle(theme.accent) }
}

/// Every download there is, with search and filters: under "All" and under the magnifying glass.
struct AllDownloads: View {
    let search: Bool

    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room
    @Environment(\.calm) private var calm
    @Environment(\.isShown) private var shown
    @State private var home = Home.shared
    @State private var job: ItemJob?
    @State private var width: CGFloat = 0
    @State private var high: CGFloat = 60
    /// Progress for sorting by it, read now and then: rows that jump all the time can't be tapped.
    @State private var pace: [String: PrismCore.Progress] = [:]
    @State private var under = false
    @State private var order = RowOrder()
    @State private var reel = Reel()
    @FocusState private var typing: Bool

    var body: some View {
        let rows = home.held.map { $0.compactMap(store.item) } ?? home.lens.shown(store.listed, missing: home.missing, progress: pace)
        Columns(open: nav.picked != nil) { nav.picked = nil } main: {
            ScrollViewReader { scroll in
                list(rows)
                    .onChange(of: home.tops) { withAnimation(Moves.change(calm)) { scroll.scrollTo(ListTop.id, anchor: .top) } }
                    .onChange(of: home.wanted, initial: true) { _, id in
                        guard let id else { return }
                        if let at = rows.firstIndex(where: { $0.id == id }) { reel.reach(at) }
                        show(id, scroll)
                    }
                    .onChange(of: home.lens) { reel.rewind() }
            }
        } detail: {
            if let id = nav.picked { ItemPanel(id: id).staysInList(id).id(id) }
        }
        .overlay(alignment: .bottom) {
            if home.picking { PickedBar(job: $job).padding(.bottom, OverBar.place(room, nav) + 14).transition(Moves.from(.bottom, calm)) }
        }
        .itemJobs($job) { _ in home.stop() }
        .environment(home)
        .onAppear { if search { typing = true } }
        .onDisappear {
            home.stop()
            home.lens.search = ""
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("downloads.all")
    }

    private struct LiveSort: Hashable { let sort: ListSort, seen: Bool }

    private func show(_ id: String, _ scroll: ScrollViewProxy) {
        Task {
            for wait in [80, 350] {
                try? await Task.sleep(for: .milliseconds(wait))
                withAnimation(Moves.change(calm)) { scroll.scrollTo(id, anchor: .center) }
            }
            if home.wanted == id { home.wanted = nil }
        }
    }

    private func list(_ rows: [Item]) -> some View {
        let side = ListRow.side(width, room)
        order.ids = rows.map(\.id)
        return List {
            ListTop(header: true)
            VStack(spacing: 0) {
                SearchField(t("Search downloads"), text: Binding { home.lens.search } set: { home.lens.search = $0 }, focus: $typing)
                    .accessibilityIdentifier("search.field")
                    .padding(.top, 6)
                filters.padding(.top, 4)
            }
            .onGeometryChange(for: Bool.self) { [high] in $0.frame(in: .global).minY < high + 40 } action: { under = $0 }
            .plainRow(side)
            ForEach(reel.cut(rows), id: \.id) { item in
                DownloadRow(item: item, missing: home.missing.contains(item.id), first: item.id == rows.first?.id, last: item.id == rows.last?.id, order: order) { job = ItemJob($0, $1) }
                    .equatable()
                    .plainRow(side)
                    .swipes(item, $job)
            }
            ReelEnd(reel: $reel, count: rows.count).plainRow(side)
            if rows.isEmpty { nothing.plainRow(side) }
            ListEnd()
        }
        .downloadList(width: $width)
        .onChange(of: Home.Order(lens: home.lens, open: [home.picking], beams: [], rows: rows.map(\.id))) { old, new in
            if new.moved(from: old) { home.moved() }
        }
        .overlay(alignment: .top) { ListVeil(height: high + 20, on: under) }
        .pinnedHeader {
            ZStack {
                let name = PageHeader(t("All downloads")) { ListMenu(counts: ListCounts(store.listed, missing: home.missing)) { job = ItemJob(.delete, rows) } }
                if home.picking { name.hidden().overlay { PickedHeader(rows: rows.map(\.id)) } } else { name }
            }
            .frame(maxWidth: 760).frame(maxWidth: .infinity)
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { high = $0 }
        }
        .animation(Moves.change(calm), value: rows.map(\.id))
        .animation(Moves.change(calm), value: home.laid)
        .task(id: LiveSort(sort: home.lens.sort, seen: shown)) {
            guard home.lens.sort.isLive else { return pace = [:] }
            guard shown else { return }
            while !Task.isCancelled {
                pace = Dictionary(store.items.compactMap { i in store.live(i.id).progress.map { (i.id, $0) } }) { a, _ in a }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    /// Four that don't overlap; anything narrower stands before them with a cross.
    private var filters: some View {
        let counts = ListCounts(store.listed, missing: home.missing)
        return Color.clear.frame(maxWidth: .infinity).frame(height: 44).overlay {
            ChipRow(inset: ListRow.side(width, room), gap: 6) {
                ForEach(narrow, id: \.name) { n in
                    Chip(n.name, icon: "close", on: true, action: n.off).accessibilityLabel("\(t("Remove the filter")): \(n.name)")
                }
                ForEach(counts.offered(home.lens.filter), id: \.self) { f in
                    // How many there are only in the chosen one: so all four fit beside each other.
                    let on = home.lens.filter == f
                    Chip(f.title, count: on ? counts[f] : nil, on: on) { home.lens.filter = f }
                        .accessibilityValue("\(counts[f])")
                        .accessibilityIdentifier("filter.\(f.rawValue)")
                }
            }
            // The list's own margins would reach into this scroll view and push the chips out of it.
            .contentMargins(.vertical, 0, for: .scrollContent)
        }
        .padding(.top, 8)
        .padding(.bottom, 10)
    }

    private var narrow: [(name: String, off: () -> Void)] {
        var all: [(name: String, off: () -> Void)] = []
        if !ListFilter.main.contains(home.lens.filter) { all.append((home.lens.filter.title, { home.lens.filter = .all })) }
        if let k = home.lens.kind { all.append((ItemKinds.name(k), { home.lens.kind = nil })) }
        if let c = home.lens.category { all.append((store.category(c).map { displayName($0.name) } ?? t("Category"), { home.lens.category = nil })) }
        if let q = home.lens.queue { all.append((store.queues.first { $0.id == q }.map { displayName($0.name) } ?? t("Queue"), { home.lens.queue = nil })) }
        return all
    }

    private var nothing: some View {
        SwiftUI.Group {
            if !home.lens.search.isEmpty {
                EmptyState(t("No matches for “{search}”", ["search": home.lens.search]), text: t("Search looks at file names, addresses and descriptions."), button: home.lens.isWide ? nil : (t("Search in all"), "search", { home.lens.widen() }))
            } else if store.listed.isEmpty {
                EmptyState(t("No downloads yet"), button: (t("Add download"), "plus", { nav.sheet = .add(nav.draft) }))
            } else {
                EmptyState(t("Nothing here with this filter"), button: (t("Show all"), nil, { home.lens.widen() }))
            }
        }
    }
}

/// The kinds of files a download can be, by the names of their colours in the core.
enum ItemKinds {
    /// In the order of the PC.
    static let all = ["type-video", "type-audio", "type-document", "type-program", "type-archive", "type-image", "type-other"]

    nonisolated static let known: Set<String> = ["type-video", "type-audio", "type-image", "type-document", "type-archive", "type-program", "type-other"]

    static func icon(_ tint: String) -> String {
        switch tint {
        case "type-video": "file-video"
        case "type-audio": "file-audio"
        case "type-image": "file-image"
        case "type-document": "file-document"
        case "type-archive": "file-archive"
        case "type-program": "file-exe"
        default: "file"
        }
    }

    static func name(_ tint: String) -> String {
        switch tint {
        case "type-video": t("Video")
        case "type-audio": t("Music")
        case "type-image": t("Images")
        case "type-document": t("Documents")
        case "type-archive": t("Compressed")
        case "type-program": t("Programs")
        default: t("Other")
        }
    }
}

// ----- what both lists are made of

/// The beginning of a list of downloads, to scroll to.
private struct ListTop: View {
    static let id = "list.top"
    let header: Bool

    var body: some View {
        Color.clear.frame(height: 0.5).accessibilityHidden(true).plainRow(0).id(Self.id)
        #if ISIM
        // isim doesn't know top margins of a list, which leave this room for the header.
        if header { Color.clear.frame(height: 54).plainRow(0) }
        #endif
    }
}

/// Room for the bar of the app, or of the picked downloads.
private struct ListEnd: View {
    @Environment(\.room) private var room
    @Environment(Home.self) private var home
    var body: some View { Color.clear.frame(height: room.bar + (home.picking ? 84 : 0) + 24).accessibilityHidden(true).plainRow(0) }
}

/// What has gone under the header is hidden by the page itself.
private struct ListVeil: View {
    let height: CGFloat
    let on: Bool
    @Environment(\.calm) private var calm

    var body: some View {
        Color.clear.frame(maxWidth: .infinity).frame(height: height)
            .background { EdgeVeil(edge: .top, solid: 0.86).toEdge(.top) }
            .opacity(on ? 1 : 0)
            .animation(.easeOut(duration: calm ? 0.1 : 0.18), value: on)
            .allowsHitTesting(false)
    }
}

extension ListRow where Leading == EmptyView, Trailing == EmptyView {
    /// Never wider than 760, in the middle of a wide window.
    static func side(_ width: CGFloat, _ room: Room) -> CGFloat { max(room.margin, (width - 760) / 2) }
}

private extension View {
    /// A row without the looks of the system's list.
    func plainRow(_ side: CGFloat) -> some View {
        listRowInsets(EdgeInsets(top: 0, leading: side, bottom: 0, trailing: side)).listRowSeparator(.hidden).listRowBackground(Color.clear)
    }

    func swipes(_ item: Item, _ job: Binding<ItemJob?>) -> some View { modifier(Swipes(item: item, job: job)) }
    func downloadList(width: Binding<CGFloat>) -> some View { modifier(DownloadListLook(width: width)) }
}

private struct DownloadListLook: ViewModifier {
    @Binding var width: CGFloat
    @Environment(Home.self) private var home
    @Environment(\.room) private var room

    func body(content: Content) -> some View {
        content
            .listStyle(.plain)
            .overlay { TapSink().allowsHitTesting(home.moving) }
            .scrollContentBackground(.hidden)
            .environment(\.defaultMinListRowHeight, 0)
            .scrollDismissesKeyboard(.interactively)
            .scrollDisabled(home.sweeping)
            .contentMargins(.bottom, room.bar, for: .scrollIndicators)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }
}

private struct Swipes: ViewModifier {
    let item: Item
    @Binding var job: ItemJob?
    @Environment(Actions.self) private var actions
    @Environment(Home.self) private var home
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        content
            .swipeActions(edge: .trailing, allowsFullSwipe: true) {
                if !home.picking { Button { Task { await actions.remove([item]) { job = ItemJob($0, $1) } } } label: { Label { Text(t("Delete")) } icon: { Image(glyph: "delete", side: 24) } }.tint(theme.danger) }
            }
            .swipeActions(edge: .leading, allowsFullSwipe: true) {
                if !home.picking, item.trashed || item.status != .completed, item.mainAction != .remove {
                    let action = item.mainAction
                    Button { Task { await actions.main(item) } } label: { Label { Text(action.title) } icon: { Image(glyph: action.icon, side: 24) } }.tint(theme.solid)
                }
            }
    }
}

/// What Prism has to say at the top of the screen, and what was shared to it and isn't over.
private struct HomeCards: View {
    @Environment(PrismStore.self) private var store
    @Environment(Home.self) private var home

    /// Which cards there are now.
    static func shown(_ store: PrismStore, _ home: Home) -> [String] {
        [
            home.notice.map { _ in "card.list" }, KeepOffer.shared.shows(store.settings) ? "card.keep" : nil, Clipboard.shared.offer ? "card.clipboard" : nil,
            store.announcement.map { "card." + $0.id },
        ].compactMap { $0 }
            + OpenShares.open(store).map { "card." + $0.id }
    }

    var body: some View {
        VStack(spacing: 8) {
            if let notice = home.notice { ListNoticeCard(notice: notice) }
            if KeepOffer.shared.shows(store.settings) { KeepCard() }
            if Clipboard.shared.offer { ClipboardCard() }
            if let note = store.announcement { AnnouncementCard(news: note) }
            OpenShares()
        }
        .padding(.top, 4)
    }
}

/// Sorting, everything finer than the four filters, and what is done with the whole list.
private struct ListMenu: View {
    let counts: ListCounts
    let empty: () -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Home.self) private var home

    var body: some View {
        Menu {
            Menu(t("Sort by")) {
                ForEach(ListSort.allCases, id: \.self) { s in
                    let on = home.lens.sort == s
                    Button { home.lens.sort(by: s) } label: {
                        if on { Label { Text(s.title) } icon: { Image(glyph: home.lens.rises ? "sort-asc" : "sort-desc") } } else { Text(s.title) }
                    }
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
            let kinds = ItemKinds.all.filter { counts.kinds[$0] != nil }
            if kinds.count > 1 || home.lens.kind != nil {
                Menu(t("Kind")) {
                    MenuChoice(t("All"), on: home.lens.kind == nil) { home.lens.kind = nil }
                    ForEach(kinds, id: \.self) { k in MenuChoice(ItemKinds.name(k), on: home.lens.kind == k) { home.lens.kind = k } }
                }
            }
            if store.settings?.showCategories != false, counts.categories.count > 1 {
                Menu(t("Category")) {
                    MenuChoice(t("All"), on: home.lens.category == nil) { home.lens.category = nil }
                    ForEach(store.categories.filter { counts.categories[$0.id] != nil }.sorted { $0.position < $1.position }, id: \.id) { c in
                        MenuChoice(displayName(c.name), on: home.lens.category == c.id) { home.lens.category = c.id }
                    }
                }
            }
            if counts.queues.count > 1 || home.lens.queue != nil {
                Menu(t("Queue")) {
                    MenuChoice(t("All"), on: home.lens.queue == nil) { home.lens.queue = nil }
                    ForEach(store.queues.filter { counts.queues[$0.id] != nil }.sorted { $0.position < $1.position }, id: \.id) { q in
                        MenuChoice(displayName(q.name), on: home.lens.queue == q.id) { home.lens.queue = q.id }
                    }
                }
            }
            let states = ListFilter.more.filter { counts[$0] > 0 || home.lens.filter == $0 }
            if !states.isEmpty {
                Menu(t("Status")) {
                    ForEach(states, id: \.self) { f in MenuChoice("\(f.title) (\(counts[f]))", on: home.lens.filter == f) { home.lens.filter = home.lens.filter == f ? .all : f } }
                }
            }
            if home.lens.filter == .trash, counts[.trash] > 0 {
                MenuItem(t("Empty trash"), icon: "trash", role: .destructive, action: empty)
            } else {
                MenuItem(t("Select"), icon: "check") { home.start(picking: nil) }
            }
        } label: {
            IconPlate(icon: "filter", dot: home.lens.isNarrow)
        }
        .accessibilityLabel(t("Sort and filter"))
        .accessibilityIdentifier("list.menu")
    }
}

/// The name of the Downloads screen, or what is picked.
struct ListHeader: View {
    var rows: [String] = []
    let folded: Bool
    @Environment(Home.self) private var home

    var body: some View {
        let name = HomeHeader(folded: folded)
        if home.picking {
            // As high as the one in whose place it stands, so the list under it stays where it is.
            name.hidden().overlay { PickedHeader(rows: rows) }
        } else {
            name
        }
    }
}

/// Instead of the header while downloads are being picked.
struct PickedHeader: View {
    let rows: [String]
    @Environment(Home.self) private var home

    var body: some View {
        HStack(spacing: 8) {
            IconButton("close", t("Cancel")) { home.stop() }.accessibilityIdentifier("pick.stop")
            Text(t("Selected: {count}", ["count": home.picked.count])).type(.title2, digits: true).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            ActionButton(home.picked.isSuperset(of: rows) ? t("Select none") : t("Select all"), kind: .ghost, small: true) { home.pick(all: rows) }
        }
        .frame(minHeight: 44)
    }
}

/// What can be done with the picked downloads, in the place of the app's bar.
struct PickedBar: View {
    @Binding var job: ItemJob?
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(Home.self) private var home
    @Environment(\.theme) private var theme

    var body: some View {
        let items = store.listed.filter { home.picked.contains($0.id) }
        let files = items.filter { $0.status == .completed && !$0.trashed && !home.missing.contains($0.id) }.map(\.file)
        let trash = !items.isEmpty && items.allSatisfy(\.trashed)
        // Nothing can be changed about what is only a link yet.
        let known = items.filter { !$0.isLink }
        HStack(spacing: 0) {
            if trash {
                button("restore", t("Restore")) { await actions.restore(items.map(\.id)); home.stop() }
            } else {
                button("play", t("Start"), on: items.contains { $0.status.canStart }) { await actions.start(items.filter(\.status.canStart).map(\.id)); home.stop() }
                button("pause", t("Pause"), on: known.contains(where: \.status.canPause)) {
                    await actions.pause(known.filter(\.status.canPause).map(\.id))
                    home.stop()
                }
                ShareLink(items: files) { face("share-up", t("Share"), on: !files.isEmpty) }.disabled(files.isEmpty)
            }
            if files.isEmpty {
                // Without files there is one way only: no menu of one line. What isn't asked about can be taken back.
                button("delete", t("Delete"), on: !items.isEmpty) {
                    await actions.remove(items) { job = ItemJob($0, $1) }
                    if job == nil { home.stop() }
                }
                .accessibilityIdentifier("pick.delete")
            } else {
                Menu { RemoveItems(items: items, files: true, gone: { if job == nil { home.stop() } }) { job = ItemJob($0, $1) } } label: { face("delete", t("Delete"), on: true) }
                    .accessibilityIdentifier("pick.delete")
            }
            if !trash {
                Menu {
                    // A finished one has nothing to wait for.
                    let open = known.filter { $0.status != .completed }
                    if !open.isEmpty { MenuItem(t("Move to queue"), icon: "queue") { job = ItemJob(.queue, open) } }
                    MenuItem(t("Move to category"), icon: "tag") { job = ItemJob(.category, known) }
                    MenuItem(t("Move to folder"), icon: "folder") { job = ItemJob(.move, known) }
                } label: { face("more", t("More (menu)"), on: !known.isEmpty) }
                .disabled(known.isEmpty)
            }
        }
        .padding(.horizontal, 6)
        .frame(maxWidth: 480)
        .frame(height: 70)
        .floats(radius: 26)
        .padding(.horizontal, 16)
    }

    private func button(_ icon: String, _ title: String, on: Bool = true, _ action: @escaping () async -> Void) -> some View {
        OnceButton(action: action) { _ in face(icon, title, on: on) }.disabled(!on).accessibilityLabel(title)
    }

    private func face(_ icon: String, _ title: String, on: Bool) -> some View {
        VStack(spacing: 4) {
            Icon(icon, size: 23, grows: false)
            Text(title).type(.tiny, most: 1.1, still: true).lineLimit(1).minimumScaleFactor(0.75)
        }
        .foregroundStyle(on ? theme.text : theme.text3)
        .frame(maxWidth: .infinity, minHeight: 58)
        .contentShape(Rectangle())
    }
}
