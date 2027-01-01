import Foundation
import PrismCore
import PrismShared
import SwiftUI

/// Where the user is. One object for the whole app. A new start begins on Downloads: who has put the
/// app away expects it as new. Only what was written into "Add download" is kept.
@Observable
final class Navigation {
    enum Tab: String, Codable, CaseIterable {
        case downloads, files, browser, send, settings
    }

    /// Screens that open over the first screen of a tab. Add yours here and in `RouteView`.
    enum Route: Hashable, Codable {
        /// A part of Settings, by its ID in the core's schema.
        case settings(String)
        /// One of the schema's own screens: "storage", "queues", "categories"…
        case screen(String)
        case tube
        /// Every download there is. `search`: the keyboard is up at once.
        case downloads(search: Bool)
        /// The files of one kind, by the ID of their category; "folders": as they lie in the phone.
        case files(String)
    }

    /// A sheet over everything. One at a time: a new one takes the place of the old one.
    enum Sheet: Identifiable, Equatable {
        /// "Add download", with what is already written in it.
        case add(String)
        /// Something the core needs to know first; `share`: what it is about (`PrismStore.shares`).
        case ask(Ask, share: String?)
        /// The detail of a download (on wide windows a column instead).
        case item(String)

        var id: String {
            switch self {
            case .add: "add"
            case .ask(let ask, _):
                switch ask {
                case .file(let capture): "file." + capture.id
                case .video(let url): "video." + url
                case .torrent(let source): "torrent." + source
                case .links(let batch): "links." + batch.id
                case .model(let source): "model." + source
                }
            case .item(let id): "item." + id
            }
        }
    }

    /// Something over the screens of a tab. The first start and a picture cover the whole window;
    /// anything else that is played or read stands above the tabs and leaves the app's bar free, so
    /// nobody gets lost there (`page`, drawn by the shell).
    enum Cover: Identifiable, Equatable {
        case onboarding
        /// What this part of the app is for (`TabIntro`).
        case intro(Tab)
        /// A downloaded file, or what plays from the web. `leave()` closes it.
        case player(String)

        var id: String {
            switch self {
            case .onboarding: "onboarding"
            case .intro(let tab): "intro." + tab.rawValue
            case .player(let item): "player." + item
            }
        }
    }

    var tab = Tab.downloads {
        didSet {
            if tab == .settings, oldValue != .settings { before = oldValue }
        }
    }
    /// Where Settings were opened from. On a phone they have no tab of their own: the bar goes on
    /// showing this one, and the arrow of Settings leads back to it.
    private(set) var before = Tab.downloads
    var paths: [Tab: [Route]] = [:]
    var sheet: Sheet? {
        didSet {
            if case .item = oldValue, !wide {
                // Closed, or something else took its place: then it doesn't open by itself some other time.
                if case .item(let id) = sheet { picked = id } else { picked = nil }
            }
        }
    }
    var cover: Cover? {
        didSet {
            guard cover != oldValue else { return }
            inner = nil
            pictured = if case .player(let id) = cover { isPicture(id) } else { false }
        }
    }

    /// The page of a video, a song or a document, drawn by the shell under its bar.
    var page: String? {
        guard case .player(let id) = cover, !pictured, !isPicture(id) else { return nil }
        return id
    }

    /// A picture was opened. It stays one also when its file is deleted while it is looked at: the
    /// viewer goes on to the next one or closes by itself.
    private var pictured = false

    /// What really covers the bars too.
    var covering: Cover? {
        get { page == nil ? cover : nil }
        set { if let newValue { cover = newValue } else if page == nil { leave() } }
    }

    /// Whether a file is a picture: those are looked at without the bars.
    @ObservationIgnored var isPicture: (String) -> Bool = { _ in false }

    /// The folder a file was opened from; the way back leads there first.
    @ObservationIgnored var under: String?
    /// The page's own step back, before it is left: from a folder to the one it is in. True when it did one.
    @ObservationIgnored var inner: (() -> Bool)?

    /// Back from the page of a video, a song or a document; what plays goes on, small.
    func leave() {
        if inner?() == true { return }
        cover = under.map { .player($0) }
        under = nil
    }

    /// Files have new names or places: the page of one goes on under its new path.
    func files(renamed: [String: String]) {
        if !pictured, case .player(let id) = cover, let new = renamed[id] { cover = .player(new) }
        for (tab, old) in parked { if let new = renamed[old.id] { parked[tab] = (new, old.under) } }
        if let old = origin?.page, let new = renamed[old] { origin?.page = new }
    }

    /// What stood over the tabs when the user went to another one; it is there again when they come back.
    @ObservationIgnored private var parked: [Tab: (id: String, under: String?)] = [:]
    /// What to show then: a video that was closed meanwhile must not begin again (nil), and a list may
    /// play the next one by now.
    @ObservationIgnored var goesOn: (String) -> String? = { $0 }

    private func uncovered(_ id: String, under folder: String?) {
        guard let id = goesOn(id) else { return }
        cover = .player(id)
        under = folder
    }

    /// The user has closed the sheet with a question about something shared, answered or not.
    @ObservationIgnored var asked: (String) -> Void = { _ in }
    /// The download shown in the second column of a wide window.
    var picked: String?
    /// The window has two columns. The detail of a download moves between its column and its sheet.
    private(set) var wide = false

    func fit(wide: Bool) {
        self.wide = wide
        if wide, case .item = sheet { sheet = nil }
        // Only over its list: on another tab or over a video it would come out of nowhere.
        if !wide, let picked, tab == .downloads, sheet == nil, cover == nil { sheet = .item(picked) }
    }

    /// Text of the "Add download" sheet, kept until it is used.
    var draft = "" { didSet { save() } }
    /// The last link that came whole from elsewhere: nobody writes it, so its panel looks at it at once.
    @ObservationIgnored private(set) var offered: String?

    func offer(_ text: String) {
        offered = text
        draft = text
        sheet = .add(text)
    }

    /// The draft that has become a download. It still stands in the panel while that goes away; ended
    /// in this moment, the app must not begin with it again.
    @ObservationIgnored var used: String?
    /// What of it is worth keeping.
    var left: String { draft == used ? "" : draft }

    /// What was just shared and started; the slip shows it (`Slip`).
    var added: [Item] = [] { didSet { if !added.isEmpty { Slip.shared.started(added, shared: true) } } }

    /// An address for Prism Browser to open (`openPage`); the browser takes it and sets it back to nil.
    var browse: String?

    /// Opens a page in Prism Browser, from anywhere. Whatever stands before the browser goes away,
    /// also Prism Tube, so the page is really seen.
    func openPage(_ url: String) {
        let tube = tab == .browser && (page != nil || paths[.browser]?.isEmpty == false)
        let from = tube ? Place(path: paths[.browser] ?? [], page: page, under: under) : nil
        go(.browser)
        origin = from
        browse = url
    }

    /// What of the Browser tab was on the screen when a page was opened from it: Prism Tube, or a video there.
    struct Place {
        var path: [Route]
        var page: String?
        var under: String?
    }
    @ObservationIgnored private var origin: Place?

    /// Back from the first page of a browser tab: to the video or the part of Prism Tube with the link
    /// that opened it. False when it wasn't opened from there; then the browser goes to its start page.
    func backToTube() -> Bool {
        guard let from = origin else { return false }
        origin = nil
        paths[.browser] = from.path
        if let page = from.page { uncovered(page, under: from.under) }
        return true
    }

    /// Files for Prism Send or converting, from another app.
    var given: [URL] = []

    /// A web page is under the bar, which can have any colour.
    var paper = false
    /// A tap on the tab where the user already is. Its first screen goes back to its beginning.
    private(set) var turns = 0
    /// The same for what isn't a view: the browser leaves its page for its start page.
    @ObservationIgnored var again: (Tab) -> Void = { _ in }

    /// Whether a part of the app that was tapped says first what it is for; true only once.
    @ObservationIgnored var introduces: (Tab) -> Bool = { _ in false }

    // ----- moving

    /// To the first screen of a tab. The page of a video closes and goes on small.
    func go(_ to: Tab) {
        uncover()
        forget(to)
        paths[to] = []
        tab = to
    }

    /// The tab that is lit in the bar. Settings have none there: the one they were opened from stays lit,
    /// and their arrow leads to it.
    var lit: Tab { tab == .settings ? before : tab }

    /// The user tapped a tab. The one where they already are goes to its beginning, another one is
    /// as they left it. Only the browser always opens with its main page: a page from before, or Prism
    /// Tube, came as a surprise there. The way back to it is on that page.
    func tap(_ to: Tab) {
        defer { if tab == to, cover == nil, sheet == nil, paths[to]?.isEmpty != false, introduces(to) { cover = .intro(to) } }
        let same = tab == to
        guard same || to == .browser else { return visit(to) }
        if to == .browser {
            let open = same ? page.map { ($0, under) } : parked[to].map { ($0.id, $0.under) }
            let was = Place(path: paths[to] ?? [], page: open?.0, under: open?.1)
            if was.page != nil || !was.path.isEmpty { aside = was }
        }
        if !same { parked[tab] = page.map { ($0, under) } }
        go(to)
        again(to)
        if same { turns += 1 }
    }

    /// To another tab and what was open there, without losing what is open here.
    private func visit(_ to: Tab) {
        parked[tab] = page.map { ($0, under) }
        uncover()
        tab = to
        if let was = parked.removeValue(forKey: to) { uncovered(was.id, under: was.under) }
    }

    /// Prism Tube, or a video over it, as it was when its tab was tapped. The main page leads back to it.
    private(set) var aside: Place?

    func backAside() {
        guard let was = aside else { return }
        aside = nil
        paths[.browser] = was.path
        if let page = was.page { uncovered(page, under: was.under) }
    }

    private func forget(_ tab: Tab) {
        parked[tab] = nil
        if tab == .browser { origin = nil }
    }

    /// The arrow of the first screen of Settings: back to where they were opened from.
    func leaveSettings() { visit(before) }

    func push(_ route: Route) {
        // Opened anew: the old way back into it is over.
        if tab == .browser { aside = nil }
        paths[tab, default: []].append(route)
    }

    func open(settings part: String?) {
        if tab == .settings { uncover() } else { visit(.settings) }
        paths[.settings] = part.map { [.settings($0)] } ?? []
    }

    /// The user closed the sheet. (Set to another value it only gives its place to something
    /// else: a question then isn't answered and stays on the home screen, see `OpenShares`.)
    func closed() {
        guard let old = sheet else { return }
        sheet = nil
        if case .ask(_, let share?) = old { asked(share) }
    }

    /// Takes away what covers the screens, so that one of them can be shown.
    func uncover() {
        sheet = nil
        under = nil
        inner = nil
        if case .player = cover { cover = nil }
    }

    func show(item id: String) {
        // A page over the tabs would hide it, and on a wide window nothing would seem to happen. From the
        // list of all downloads the way back leads to that list.
        if tab == .downloads, page == nil, case .downloads = paths[.downloads]?.last {} else { go(.downloads) }
        picked = id
        sheet = wide ? nil : .item(id)
    }

    func ask(_ ask: Ask, share: String? = nil) { sheet = .ask(ask, share: share) }

    func path(_ tab: Tab) -> Binding<[Route]> {
        Binding { self.paths[tab] ?? [] } set: { self.paths[tab] = $0 }
    }

    // ----- staying

    private struct Saved: Codable {
        var draft: String
        /// When it was written.
        var at: Date?
    }

    /// What was being written when the last run ended. It waits for the list (`goOn`).
    @ObservationIgnored private var back: Saved?

    private static let key = "navigation"
    @ObservationIgnored private var saving: Task<Void, Never>?
    @ObservationIgnored private let keeps: Bool

    init(keeps: Bool = true) {
        self.keeps = keeps
        guard keeps, let data = UserDefaults.standard.object(forKey: Self.key) as? Data, let s = try? JSONDecoder().decode(Saved.self, from: data) else { return }
        draft = s.draft
        if !s.draft.isEmpty { back = s }
    }

    /// The list is here: a link that became a download in the last moment of that run isn't in "Add
    /// download" any more. Its panel was only closing, and a tap would download it once more.
    func goOn(_ items: [Item]) {
        guard let was = back else { return }
        back = nil
        // Something else was written meanwhile.
        guard draft == was.draft, let at = was.at, Self.became(was.draft, since: at, items) else { return }
        draft = ""
        saveNow()
    }

    nonisolated static func became(_ draft: String, since at: Date, _ items: [Item]) -> Bool {
        let links = draft.split(whereSeparator: \.isWhitespace).map(String.init)
        let from = Int64(at.timeIntervalSince1970 * 1000)
        return items.contains { i in i.addedAt >= from && links.contains { Slip.same(i, $0) } }
    }

    private func save() {
        guard keeps else { return }
        saving?.cancel()
        saving = Task {
            try? await Task.sleep(for: .milliseconds(400))
            if !Task.isCancelled { saveNow() }
        }
    }

    /// Before the app goes to sleep.
    func saveNow() {
        // Until the list is here the last run's words stand.
        guard keeps, back == nil else { return }
        saving?.cancel()
        if let data = try? JSONEncoder().encode(Saved(draft: left, at: .now)) { UserDefaults.standard.set(data, forKey: Self.key) }
    }
}
