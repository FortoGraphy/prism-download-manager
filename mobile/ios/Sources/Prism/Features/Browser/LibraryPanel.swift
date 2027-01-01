import PrismCore
import PrismShared
import SwiftUI

/// Bookmarks and history.
struct LibraryPanel: View {
    let browser: BrowserModel
    enum Part { case bookmarks, history }
    @State var part: Part
    @State private var clearing = false
    @State private var renaming: Bookmark?
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(part == .bookmarks ? t("Bookmarks") : t("History"), height: .tall) {
            Segments(t("Bookmarks and history"), [.init(.bookmarks, t("Bookmarks"), icon: "star"), .init(.history, t("History"), icon: "history")], value: $part)
            switch part {
            case .bookmarks: bookmarks
            case .history: HistoryList(browser: browser) { clearing = true }
            }
        }
        .sheet(isPresented: $clearing) { ClearBrowsingPanel(browser: browser) }
        .sheet(item: $renaming) { BookmarkNamePanel(browser: browser, bookmark: $0) }
    }

    @ViewBuilder private var bookmarks: some View {
        if browser.bookmarks.isEmpty {
            EmptyState(t("No bookmarks yet"), text: t("Add a page with the star in the browser's menu."))
        } else {
            LazyVStack(spacing: 0) {
                ForEach(browser.bookmarks, id: \.id) { b in
                    ListRow(b.title, detail: Address.host(b.url), titleLines: 1, action: { browser.sheet = nil; browser.open(b.url) }, leading: { SiteTile(url: b.url) }, trailing: {
                        Menu {
                            MenuItem(t("Rename"), icon: "rename") { renaming = b }
                            BookmarkMenu(browser: browser, bookmark: b, isPrivate: browser.inPrivate)
                        } label: { IconPlate(icon: "more", kind: .bare) }
                            .accessibilityLabel(t("More options"))
                    })
                }
            }
        }
    }
}

extension Bookmark: Identifiable {}

private struct BookmarkNamePanel: View {
    let browser: BrowserModel
    let bookmark: Bookmark
    @State private var title = ""
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Panel(t("Rename")) {
            Field(t("Name"), text: $title, submit: .done) { save() }
        } footer: {
            ActionButton(t("Save"), wide: true) { save() }.disabled(title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .onAppear { title = bookmark.title }
    }

    private func save() {
        let new = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !new.isEmpty else { return }
        Task { await browser.save(bookmark, title: new); dismiss.forSure() }
    }
}

/// Pages by days, read by a hundred.
private struct HistoryList: View {
    let browser: BrowserModel
    let clear: () -> Void
    @State private var search = ""
    @State private var visits: [Visit] = []
    @State private var state = Loaded<Void>.reading
    @State private var more = true
    @State private var reading = false
    @State private var again = 0
    @Environment(\.theme) private var theme

    private struct Turn: Equatable { var search: String; var again: Int }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SearchField(t("Search history"), text: $search)
            switch state {
            case .reading: if visits.isEmpty { SkeletonRows() }
            case .failed(let p): ProblemState(problem: p) { _ in again += 1 }
            case .ready:
                if visits.isEmpty {
                    if search.isEmpty {
                        EmptyState(t("No history yet"), text: browser.settings?.history == false ? t("Saving history is switched off in Settings.") : t("Pages you visit appear here. Private tabs never do."))
                    } else {
                        EmptyState(t("No matches for “{search}”", ["search": search]))
                    }
                }
            }
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(Array(visits.enumerated()), id: \.element.id) { i, v in
                    // One view for each, whatever is in it: only then is a long list made as it is seen.
                    VStack(alignment: .leading, spacing: 0) {
                        if i == 0 || day(visits[i - 1]) != day(v) {
                            PartHeader(title(v.at), link: i == 0 ? t("Clear") : nil, spoken: t("Clear browsing data"), action: clear)
                        }
                        row(v)
                    }
                    .onAppear { if i == visits.count - 1 { Task { await readMore() } } }
                }
            }
        }
        .task(id: Turn(search: search, again: again)) {
            if !search.isEmpty { try? await Task.sleep(for: .milliseconds(150)) }
            guard !Task.isCancelled else { return }
            do {
                let list = try await browser.history(search, offset: 0)
                guard !Task.isCancelled else { return }
                visits = list
                more = list.count == 100
                state = .ready(())
            } catch {
                if !Task.isCancelled, let p = Problem(error) { visits = []; state = .failed(p) }
            }
        }
        .onChange(of: browser.recent) { again += 1 }
    }

    private func day(_ v: Visit) -> Date { Calendar.current.startOfDay(for: Date(timeIntervalSince1970: Double(v.at) / 1000)) }

    private func row(_ v: Visit) -> some View {
        ListRow(v.title.isEmpty ? v.host : v.title, detail: "\(time(v.at)) · \(Address.host(v.url))", titleLines: 1, action: { browser.sheet = nil; browser.open(v.url) }, leading: { SiteTile(url: v.url) }, trailing: {
            Menu {
                MenuItem(t("Open in a new tab"), icon: "plus") { browser.sheet = nil; browser.newTab(v.url, isPrivate: browser.inPrivate) }
                MenuItem(t("Copy address"), icon: "copy") { browser.copy(v.url) }
                MenuItem(t("Delete from history"), icon: "trash", role: .destructive) { Task { await delete(v) } }
            } label: { IconPlate(icon: "more", kind: .bare) }
                .accessibilityLabel(t("More options"))
        })
    }

    private func title(_ at: Int64) -> String {
        let date = Date(timeIntervalSince1970: Double(at) / 1000)
        if Calendar.current.isDateInToday(date) { return t("Today") }
        if Calendar.current.isDateInYesterday(date) { return t("Yesterday") }
        return date.formatted(Date.FormatStyle(date: .long, time: .omitted, locale: Language.shared.locale))
    }

    private func time(_ at: Int64) -> String {
        Date(timeIntervalSince1970: Double(at) / 1000).formatted(Date.FormatStyle(date: .omitted, time: .shortened, locale: Language.shared.locale))
    }

    private func delete(_ v: Visit) async {
        if await browser.delete(visit: v.id) { visits.removeAll { $0.id == v.id } }
    }

    private func readMore() async {
        guard more, !reading else { return }
        reading = true
        defer { reading = false }
        let search = search
        guard let list = try? await browser.history(search, offset: visits.count), search == self.search else { return }
        let known = Set(visits.map(\.id))
        visits += list.filter { !known.contains($0.id) }
        more = list.count == 100
    }
}

/// Deleting what browsing has left behind; also for Settings.
struct ClearBrowsingPanel: View {
    var browser = BrowserModel.shared
    /// Hours back; 0 is everything.
    @State private var hours = 0
    /// Without cookies: they would sign the user out everywhere.
    @State private var what: Set<BrowserModel.Trace> = [.history, .cache]
    @Environment(\.dismiss) private var dismiss
    @Environment(Notices.self) private var notices

    var body: some View {
        Panel(t("Clear browsing data")) {
            Flow {
                ForEach([(1, t("Last hour")), (24, t("Last day")), (24 * 7, t("Last week")), (0, t("Everything"))], id: \.0) { h, name in
                    Chip(name, on: hours == h) { hours = h }.accessibilityIdentifier("clear.\(h)")
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(t("From when"))
            VStack(spacing: 0) {
                line(.history, t("History"), t("Visited pages and suggestions from them"))
                line(.cookies, t("Cookies and data of sites"), t("You will be signed out everywhere in the browser"))
                line(.cache, t("Saved parts of pages"), t("Pictures and files kept so that pages load faster"))
                line(.tabs, t("Open tabs"), nil)
            }
        } footer: {
            ActionButton(t("Clear"), icon: "trash", kind: .danger, wide: true) {
                do {
                    try await browser.clear(what, since: hours == 0 ? nil : Date(timeIntervalSinceNow: Double(-3600 * hours)))
                    dismiss.forSure()
                    notices.say(t("Browsing data cleared"), icon: "trash")
                } catch {
                    notices.fail(error)
                }
            }
            .disabled(what.isEmpty)
        }
    }

    private func line(_ one: BrowserModel.Trace, _ title: String, _ detail: String?) -> some View {
        Toggle(isOn: Binding { what.contains(one) } set: { if $0 { what.insert(one) } else { what.remove(one) } }) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).type(.body)
                if let detail { SecondLine(detail) }
            }
        }
        .toggleStyle(.prism)
        .padding(.vertical, 6)
    }
}

private struct SecondLine: View {
    let text: String
    init(_ text: String) { self.text = text }
    @Environment(\.theme) private var theme
    var body: some View { Text(text).type(.caption).foregroundStyle(theme.text2) }
}
