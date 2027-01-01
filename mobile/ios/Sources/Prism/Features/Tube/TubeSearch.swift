import PrismCore
import PrismShared
import SwiftUI

/// Searching: words while writing, then videos, channels and playlists without an end.
struct TubeSearchPage: View {
    let first: String
    /// Whether it was opened for music.
    private let began: Bool
    @State private var music: Bool
    @State private var text: String
    /// What the results are for; nil: the words are being written.
    @State private var asked: String?
    @State private var hints: [TubeSuggestion] = []
    @State private var filter = TubeSearchFilter(kind: .all, sort: .relevance, duration: .any, date: .any, features: [])
    @State private var songs = TubeMusicKind.all
    @State private var results = Loaded<TubePager>.reading
    @State private var corrected: String?
    @State private var again = 0
    /// What the results are the answer to: who comes back from a video or a channel sees them as they were.
    @State private var done: Question?
    @State private var filtering = false
    @FocusState private var typing: Bool
    private let desk = TubeDesk.shared
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    init(first: String, music: Bool) {
        self.first = first
        began = music
        guard let was = Self.last, was.first == first, was.began == music else {
            _music = State(initialValue: music)
            _text = State(initialValue: first)
            _asked = State(initialValue: first.isEmpty ? nil : first)
            return
        }
        _music = State(initialValue: was.question.music)
        _text = State(initialValue: was.question.text ?? "")
        _asked = State(initialValue: was.question.text)
        _filter = State(initialValue: was.question.filter)
        _songs = State(initialValue: was.question.songs)
        _again = State(initialValue: was.question.again)
        _corrected = State(initialValue: was.corrected)
        _results = State(initialValue: .ready(was.pager))
        _done = State(initialValue: was.question)
    }

    /// The last search with its results. The page is made anew when the user comes back to Prism Tube from
    /// another part of the app, and then it goes on with this. Forgotten when a search is opened anew.
    private struct Last {
        let first: String, began: Bool, question: Question, pager: TubePager, corrected: String?
    }
    private static var last: Last?
    static func anew() { last = nil }

    private struct Question: Equatable {
        var text: String?
        var music: Bool
        var filter: TubeSearchFilter
        var songs: TubeMusicKind
        var again: Int
    }

    var body: some View {
        Screen(width: 1080) { EmptyView() } content: {
            SearchField(music ? t("Songs, albums, artists") : t("Videos, channels, playlists"), text: $text, focus: $typing)
                .onSubmit { search(text) }
                .accessibilityIdentifier("tube.search.field")
            chips.padding(.top, 14)
            if asked == nil { words } else { found }
        }
        .navigationTitle(t("Search"))
        .task { if first.isEmpty, asked == nil { typing = true } }
        .onChange(of: text) { _, new in if new != asked { asked = nil } }
        .task(id: text) { await suggest() }
        .task(id: Question(text: asked, music: music, filter: filter, songs: songs, again: again)) { await ask() }
        .sheet(isPresented: $filtering) { TubeFilterPanel(filter: $filter) }
    }

    // ----- what to look for

    private var chips: some View {
        TubeChips {
            if music {
                ForEach([(TubeMusicKind.all, t("All")), (.songs, t("Songs")), (.albums, t("Albums")), (.artists, t("Artists")), (.playlists, t("Playlists"))], id: \.0) { kind, title in
                    Chip(title, on: songs == kind) { songs = kind }
                }
            } else {
                let extra = (filter.sort != .relevance ? 1 : 0) + (filter.duration != .any ? 1 : 0) + (filter.date != .any ? 1 : 0)
                ForEach([(TubeSearchKind.all, t("All")), (.videos, t("Videos")), (.channels, t("Channels")), (.playlists, t("Playlists")), (.shorts, t("Shorts"))], id: \.0) { kind, title in
                    Chip(title, on: filter.kind == kind) { filter.kind = kind }
                }
                Chip(t("Filters"), icon: "filter", count: extra > 0 ? extra : nil, on: extra > 0) { filtering = true }.accessibilityIdentifier("tube.filter")
            }
            Chip(t("Music"), icon: "music-note", on: music) { music.toggle() }.accessibilityIdentifier("tube.music")
        }
    }

    @ViewBuilder private var words: some View {
        if hints.isEmpty, text.isEmpty {
            EmptyState(t("What would you like to watch?"), text: t("Search for a video, a channel or a song. A link from YouTube works too."))
        } else {
            LazyVStack(spacing: 0) {
                ForEach(hints, id: \.text) { hint in
                    HStack(spacing: 4) {
                        Button { search(hint.text) } label: {
                            HStack(spacing: 14) {
                                Icon(hint.mine ? "history" : "search", size: 20).foregroundStyle(theme.text3)
                                Text(hint.text).type(.body).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .frame(minHeight: 50)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(PressStyle(scale: 0.99))
                        if hint.mine {
                            IconButton("close", t("Forget “{search}”", ["search": hint.text]), kind: .bare, size: 16) {
                                hints.removeAll { $0.text == hint.text }
                                await actions.attempt { try await desk.core?.tubeForgetSearch(text: hint.text) }
                            }
                            .foregroundStyle(theme.text3)
                        }
                    }
                    Hairline().padding(.leading, 34)
                }
            }
            .padding(.top, 8)
        }
    }

    private func suggest() async {
        guard asked == nil, let core = desk.core else { return }
        if !text.isEmpty {
            try? await Task.sleep(for: .milliseconds(180))
            guard !Task.isCancelled else { return }
        }
        let new = await core.tubeSuggest(text: text)
        if !Task.isCancelled { hints = new }
    }

    private func search(_ words: String) {
        let clean = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        typing = false
        if clean.contains("://") || clean.hasPrefix("youtu"), tubeTarget(url: clean) != nil {
            Task { await desk.open(url: clean) }
            return
        }
        text = clean
        asked = clean
    }

    // ----- what was found

    @ViewBuilder private var found: some View {
        switch results {
        case .reading: TubeSkeleton(rows: 6)
        case .failed(let problem): ProblemState(problem: problem) { _ in again += 1 }
        case .ready(let pager):
            if let corrected {
                Button { search(corrected) } label: {
                    HStack(spacing: 6) {
                        Text(t("Did you mean")).foregroundStyle(theme.text2)
                        Text(corrected).fontWeight(.semibold).foregroundStyle(theme.accent)
                    }
                    .type(.label).frame(minHeight: 44)
                }
                .buttonStyle(PressStyle())
            }
            if pager.items.isEmpty, pager.next == nil {
                EmptyState(t("No matches for “{search}”", ["search": asked ?? ""]), text: t("Try other words or take some filters away."))
            } else {
                TubeItems(pager: pager).padding(.top, 6)
            }
        }
    }

    private func ask() async {
        guard let asked else { return }
        let question = Question(text: asked, music: music, filter: filter, songs: songs, again: again)
        guard question != done else { return }
        done = nil
        results = .reading
        corrected = nil
        do {
            let core = try store.ready()
            let page = music ? try await core.tubeMusicSearch(query: asked, kind: songs) : try await core.tubeSearch(query: asked, filter: filter)
            guard !Task.isCancelled else { return }
            corrected = page.correctedQuery.flatMap { $0 == asked ? nil : $0 }
            let pager = TubePager(items: page.items, next: page.next)
            results = .ready(pager)
            done = question
            Self.last = Last(first: first, began: began, question: question, pager: pager, corrected: corrected)
        } catch {
            if !Task.isCancelled, let problem = Problem(error) { results = .failed(problem) }
        }
    }
}

private struct TubeFilterPanel: View {
    @Binding var filter: TubeSearchFilter
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Panel(t("Filters")) {
            part(t("Sort by"), [(TubeSearchSort.relevance, t("Best match")), (.popularity, t("Most viewed"))], $filter.sort)
            part(t("Uploaded"), [(TubeSearchDate.any, t("Any time")), (.today, t("Today")), (.thisWeek, t("This week")), (.thisMonth, t("This month")), (.thisYear, t("This year"))], $filter.date)
            part(t("Length"), [(TubeSearchDuration.any, t("Any length")), (.short, t("Short")), (.medium, t("Medium")), (.long, t("Long"))], $filter.duration)
        } footer: {
            HStack(spacing: 10) {
                ActionButton(t("Clear filters"), kind: .secondary, wide: true) { filter = TubeSearchFilter(kind: filter.kind, sort: .relevance, duration: .any, date: .any, features: []) }
                ActionButton(t("Show results"), wide: true) { dismiss.forSure() }
            }
        }
    }

    private func part<V: Hashable>(_ title: String, _ all: [(V, String)], _ value: Binding<V>) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).type(.label).foregroundStyle(.secondary).accessibilityAddTraits(.isHeader)
            Flow(spacing: 8) {
                ForEach(all, id: \.0) { v, name in Chip(name, on: value.wrappedValue == v) { value.wrappedValue = v } }
            }
        }
    }
}
