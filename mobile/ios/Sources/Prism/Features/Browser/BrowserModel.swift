import Foundation
#if !ISIM
import Network
#endif
import PrismCore
import PrismShared
import SwiftUI
import UIKit
import WebKit

/// Prism Browser: its tabs, what is kept of them, and everything pages want from the app. One for
/// the whole app, so pages live on when the screen is drawn again.
@Observable
final class BrowserModel {
    static let shared = BrowserModel(store: AppModel.shared.store, nav: AppModel.shared.nav, notices: AppModel.shared.notices)

    enum Saved: Equatable {
        case reading
        case ready
        case failed(Problem)
    }

    /// What is open over the page; one at a time.
    enum Sheet: String, Identifiable {
        case menu, finds, bookmarks, history, view, site, account
        /// The same for all: from the menu to the history it is one sheet with other content, not
        /// one that goes down and another that comes up.
        var id: Bool { true }
    }

    private(set) var tabs: [BrowserTab] = []
    private(set) var currentID: String?
    private(set) var saved = Saved.reading
    private(set) var bookmarks: [Bookmark] = []
    private(set) var recent: [Visit] = []
    /// The bookmarks and the history couldn't be opened; what is added now is lost with the app.
    private(set) var notice: PrismCore.Notice?
    /// Downloads the core is just asking about.
    private(set) var asking = 0
    var sheet: Sheet? { didSet { if let sheet { shownSheet = sheet } } }
    /// Stays while the sheet slides away.
    private(set) var shownSheet = Sheet.menu
    /// The grid of tabs.
    var overview = false
    /// The grid shows private tabs.
    var overviewPrivate = false
    /// The address is being written.
    var editing = false
    /// Prism isn't on the screen: private pages are covered, also in the app switcher.
    private(set) var away = false
    @ObservationIgnored private var cameAt: TimeInterval?
    /// The size of pages, 0.5…2.
    private(set) var zoom: Double
    /// Pages that have a dark look use it with Prism's dark theme.
    private(set) var darkPages: Bool
    /// "ask", "tube" or "web".
    private(set) var youtube: String
    /// A video Prism Tube should open; it takes it and sets it back to nil.
    var forTube: String?

    @ObservationIgnored let account: GoogleAccount
    @ObservationIgnored private let store: PrismStore
    @ObservationIgnored private let nav: Navigation
    @ObservationIgnored private let notices: Notices
    @ObservationIgnored private let shots: PageShots
    @ObservationIgnored private let prefs: UserDefaults
    @ObservationIgnored private let ears = PageEars()
    @ObservationIgnored private let keeper = PageKeeper()
    @ObservationIgnored private var privateStore: WKWebsiteDataStore?
    @ObservationIgnored private var rules: WKContentRuleList?
    @ObservationIgnored private var saving: Task<Void, Never>?
    @ObservationIgnored private var started: Task<Void, Never>?
    /// What a site may use until Prism ends: "host camera".
    @ObservationIgnored private var allowed: [String: Bool] = [:]
    @ObservationIgnored private var afterSheet: (() -> Void)?
    @ObservationIgnored private var watchers: [any NSObjectProtocol] = []
    @ObservationIgnored private var follows = ""

    /// Pages that stay in memory; older ones sleep and load again when shown.
    private static let awake = 5

    init(store: PrismStore, nav: Navigation, notices: Notices, shots: PageShots = .shared, prefs: UserDefaults = .standard, account: GoogleAccount = .shared) {
        self.account = account
        self.store = store
        self.nav = nav
        self.notices = notices
        self.shots = shots
        self.prefs = prefs
        zoom = prefs.object(forKey: "browser.zoom") as? Double ?? 1
        darkPages = prefs.object(forKey: "browser.dark") as? Bool ?? true
        youtube = prefs.string(forKey: "browser.youtube") ?? "ask"
        ears.browser = self
        keeper.browser = self
        // The tab of the browser tapped once more: its start page, wherever the user is in it.
        nav.again = { [weak self] in if $0 == .browser { self?.toBeginning() } }
        watchApp()
    }

    var settings: BrowserSettings? { store.settings?.mobile.browser }
    var current: BrowserTab? { tabs.first { $0.id == currentID } }
    var inPrivate: Bool { current?.isPrivate ?? false }
    var publicTabs: [BrowserTab] { tabs.filter { !$0.isPrivate } }
    var privateTabs: [BrowserTab] { tabs.filter(\.isPrivate) }

    // ----- start and end

    /// Once the core runs. Again only after a failure.
    func start() async {
        if let started { return await started.value }
        let t = Task { await read() }
        started = t
        await t.value
        if case .failed = saved { started = nil }
    }

    private func read() async {
        guard let core = store.core else { return saved = .failed(Problem(tk("Prism is still starting."), fix: .retry)) }
        saved = .reading
        notice = core.browserNotice()
        do {
            let list = try await core.browserTabs()
            // Tabs opened by a link meanwhile stay behind them.
            let known = Set(tabs.map(\.id))
            tabs = list.filter { !known.contains($0.id) }.map(BrowserTab.init) + tabs
            if currentID == nil {
                currentID = tabs.max { $0.usedAt < $1.usedAt }?.id
                // A new start begins with the main page; the last page is one tap away on it.
                current?.atStart = true
            }
            saved = .ready
        } catch {
            // Without them read, saving would only add to them: see the core's `browserSaveTabs`.
            saved = Problem(error).map { .failed($0) } ?? .ready
        }
        if current == nil { newTab(show: false) }
        // A page from a link doesn't wait for these.
        Task { await readLists() }
        shots.tidy(keep: Set(publicTabs.map(\.id)))
    }

    private func readLists() async {
        guard let core = store.core else { return }
        bookmarks = (try? await core.bookmarks()) ?? bookmarks
        await readRecent()
    }

    func readRecent() async {
        guard let core = store.core else { return }
        var had: Set<String> = []
        let list = (try? await core.browserHistory(query: "", limit: 60, offset: 0)) ?? []
        // One row for a page, however often it was opened.
        recent = Array(list.filter { had.insert(Address.page($0.url)).inserted }.prefix(12))
    }

    /// Tries the saved bookmarks and tabs again.
    func reopen() async {
        guard let core = store.core else { return }
        do {
            if try await core.browserReopen() {
                started = nil
                await start()
            } else {
                notice = core.browserNotice()
            }
        } catch {
            notices.fail(error)
        }
    }

    private func watchApp() {
        func on(_ name: Notification.Name, _ run: @escaping @MainActor @Sendable () -> Void) {
            watchers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { _ in OnMain.run(run) })
        }
        on(UIApplication.willResignActiveNotification) { [weak self] in self?.away = true }
        on(UIApplication.didBecomeActiveNotification) { [weak self] in self?.came() }
        on(UIApplication.didEnterBackgroundNotification) { [weak self] in self?.left() }
        on(UIApplication.didReceiveMemoryWarningNotification) { [weak self] in self?.rest(keep: 1) }
    }

    private func came() {
        away = false
        cameAt = ProcessInfo.processInfo.systemUptime
        // iOS ends pages of an app that isn't open. The one on the screen simply loads again.
        if let current, current.crashed { current.page?.again() }
    }

    private func left() {
        if settings?.closePrivate == true { closePrivate() }
        saveNow()
    }

    // ----- tabs

    /// Opens an address in a tab of its own; without one the start page, or the page from Settings.
    @discardableResult
    func newTab(_ url: String? = nil, isPrivate: Bool = false, opener: BrowserTab? = nil, show: Bool = true) -> BrowserTab {
        let tab = BrowserTab(desktop: settings?.desktopSite ?? false, isPrivate: isPrivate)
        tab.opener = opener?.id
        // An opened link belongs next to its page.
        if let opener, let at = tabs.firstIndex(where: { $0.id == opener.id }) { tabs.insert(tab, at: at + 1) } else { tabs.append(tab) }
        if show || currentID == nil { select(tab) }
        let home = settings?.home.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if let url {
            open(url, in: tab)
        } else if show, !home.isEmpty, !isPrivate, let target = store.core?.browserTarget(input: home) {
            open(target, in: tab)
        }
        changed()
        return tab
    }

    /// Puts a tab made elsewhere into the list.
    func adopt(_ tab: BrowserTab, at place: Int) {
        tabs.insert(tab, at: min(place, tabs.count))
        if currentID == nil { currentID = tab.id }
    }

    func select(_ tab: BrowserTab) {
        if let old = current, old.id != tab.id { pictured(old, after: 0) }
        tab.usedAt = .now
        currentID = tab.id
        sight(tab, true)
        editing = false
        overview = false
        wake(tab)
        rest(keep: Self.awake)
        changed()
    }

    /// Makes the page of a tab that is shown and has none.
    func wake(_ tab: BrowserTab) {
        guard tab.page == nil, !tab.atStart, tab.failure == nil, !tab.url.isEmpty else {
            if tab.crashed { tab.page?.again() }
            return
        }
        attach(tab).restore(tab.state, url: tab.url)
    }

    @discardableResult
    private func attach(_ tab: BrowserTab, configuration: WKWebViewConfiguration? = nil) -> WebPage {
        if let page = tab.page { return page }
        let page = WebPage(tab: tab, browser: self, configuration: configuration ?? self.configuration(isPrivate: tab.isPrivate))
        tab.wake(page)
        return page
    }

    /// The page of the open tab came into sight, or something covers it: another tab of Prism, the start
    /// page, a video. Only what somebody listens to goes on, and what can't be interrupted.
    func sight(_ tab: BrowserTab, _ seen: Bool) {
        tab.resting?.cancel()
        tab.resting = nil
        if seen {
            if tab.rests { tab.rests = false }
            // The system ended it while nobody looked.
            if tab.crashed { tab.page?.again() }
            return
        }
        guard !tab.rests else { return }
        tab.resting = Task { [weak tab] in
            // Somebody who only looks elsewhere for a moment finds it going on.
            try? await Task.sleep(for: .seconds(1))
            while !Task.isCancelled, let tab {
                // A form on its way or a question can't be repeated.
                if !tab.loading, tab.asks.isEmpty, await tab.page?.isHeard() != true, !Task.isCancelled {
                    tab.rests = true
                    return
                }
                try? await Task.sleep(for: .seconds(5))
            }
        }
    }

    /// Puts the pages used the longest time ago to sleep.
    private func rest(keep: Int) {
        let live = tabs.filter { $0.page != nil && $0.id != currentID }.sorted { $0.usedAt > $1.usedAt }
        for tab in live.dropFirst(max(0, keep - 1)) {
            // A form being sent or a question can't be repeated.
            if tab.loading || !tab.asks.isEmpty { continue }
            #if ISIM
            tab.sleep()
            #else
            // Music from a page goes on while the user is elsewhere.
            Task {
                let plays = await tab.page?.view.requestMediaPlaybackState() == .playing
                if !plays, tab.id != currentID { tab.sleep() }
            }
            #endif
        }
    }

    /// Closes a tab. `undo`: offer to bring it back; a private one is gone for good.
    func close(_ tab: BrowserTab, undo: Bool = true) {
        guard let at = tabs.firstIndex(where: { $0.id == tab.id }) else { return }
        let was = currentID == tab.id
        tab.sleep()
        tabs.remove(at: at)
        if tab.isPrivate { forgetPrivate() } else { shots.remove(tab.id) }
        if was {
            let next = tabs.first { $0.id == tab.opener } ?? tabs[..<min(at, tabs.count)].last { $0.isPrivate == tab.isPrivate }
                ?? tabs.first { $0.isPrivate == tab.isPrivate } ?? tabs.last
            currentID = next?.id
            if let next { overview ? () : wake(next) } else { newTab(show: false) }
        }
        changed()
        guard undo, !tab.isPrivate, !tab.url.isEmpty else { return }
        let current = currentID
        notices.undo(t("Tab closed"), icon: "close") { [weak self] in
            guard let self, !tabs.contains(where: { $0.id == tab.id }) else { return }
            tabs.insert(tab, at: min(at, tabs.count))
            // The empty tab that only stood in for it.
            if tabs.count == 2, let empty = tabs.first(where: { $0.id == current }), empty.url.isEmpty { tabs.removeAll { $0.id == empty.id } }
            if was { currentID = tab.id; if !overview { wake(tab) } }
            changed()
        }
    }

    func closeAll(isPrivate: Bool) {
        if isPrivate {
            closePrivate()
            return
        }
        let all = publicTabs
        guard !all.isEmpty else { return }
        for t in all { t.sleep() }
        let was = currentID
        tabs.removeAll { !$0.isPrivate }
        currentID = privateTabs.last?.id
        if current == nil { newTab(show: false) }
        changed()
        let real = all.filter { !$0.url.isEmpty }
        guard !real.isEmpty else { return }
        notices.undo(t("{count} tabs closed", ["count": real.count]), icon: "close") { [weak self] in
            guard let self else { return }
            tabs = all + tabs.filter { !$0.url.isEmpty || $0.isPrivate }
            currentID = was
            if !overview, let current { wake(current) }
            changed()
        }
    }

    func closePrivate() {
        let all = privateTabs
        guard !all.isEmpty else { return }
        for t in all { t.sleep() }
        tabs.removeAll(where: \.isPrivate)
        forgetPrivate()
        overviewPrivate = false
        if current == nil {
            currentID = publicTabs.max { $0.usedAt < $1.usedAt }?.id
            if current == nil { newTab(show: false) } else if let current, !overview { wake(current) }
        }
        changed()
    }

    /// With the last private tab goes everything its pages have stored: that was only in memory.
    private func forgetPrivate() {
        guard privateTabs.isEmpty, let store = privateStore else { return }
        privateStore = nil
        allowed = allowed.filter { !$0.key.hasPrefix("private ") }
        store.removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast) {}
    }

    /// Something of the tabs is different; they are saved a moment later.
    func changed() {
        saving?.cancel()
        saving = Task {
            try? await Task.sleep(for: .milliseconds(900))
            if !Task.isCancelled { saveNow() }
        }
    }

    private func saveNow() {
        saving?.cancel()
        guard let core = store.core, saved != .reading else { return }
        for t in publicTabs { t.keepState() }
        let list = publicTabs.filter { !$0.url.isEmpty }.map(\.saved)
        let work = UIApplication.shared.beginBackgroundTask()
        Task {
            do { try await core.browserSaveTabs(tabs: list) } catch { appLog(level: "warn", message: "the tabs aren't saved: \(error)") }
            if work != .invalid { UIApplication.shared.endBackgroundTask(work) }
        }
    }

    // ----- pictures of pages

    func pictured(_ tab: BrowserTab, after ms: Int) {
        Task {
            if ms > 0 { try? await Task.sleep(for: .milliseconds(ms)) }
            guard let image = await tab.page?.picture() else { return }
            tab.preview = image
            if !tab.isPrivate { shots.save(image, id: tab.id) }
        }
    }

    func readPicture(_ tab: BrowserTab) async {
        guard tab.preview == nil, !tab.isPrivate, let image = await shots.read(tab.id), tab.preview == nil else { return }
        tab.preview = image
    }

    func openOverview() {
        overviewPrivate = inPrivate
        editing = false
        guard let current else { return overview = true }
        Task {
            // The page as it is now, unless taking it is slow.
            let picture = Task { await current.page?.picture() }
            let late = Task {
                guard (try? await Task.sleep(for: .milliseconds(200))) != nil, !Task.isCancelled else { return false }
                overview = true
                return true
            }
            if let image = await picture.value {
                current.preview = image
                if !current.isPrivate { shots.save(image, id: current.id) }
            }
            late.cancel()
            // Once only: by now the user can have picked a tab there.
            if !(await late.value) { overview = true }
        }
    }

    // ----- going somewhere

    /// What was written into the address bar: an address, or something to search for.
    func go(_ input: String) async {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return editing = false }
        guard let target = try? await store.run({ $0.browserTarget(input: text) }) else { return }
        let tab = current ?? newTab()
        tab.typed = !text.lowercased().hasPrefix("https://")
        tab.dialogs.reset()
        editing = false
        open(target, in: tab)
    }

    func open(_ url: String, in tab: BrowserTab? = nil) {
        guard let tab = tab ?? current else { return }
        if url.lowercased().hasPrefix("magnet:") { return take(url, from: tab) }
        tab.url = url
        tab.title = ""
        tab.atStart = false
        tab.files.reset()
        attach(tab).load(url)
        changed()
    }

    /// An address from elsewhere in Prism (`Navigation.openPage`). The tab on the start page is used,
    /// otherwise a new one.
    func bring(_ url: String) {
        sheet = nil
        editing = false
        guard let u = URL(string: url), Address.isWeb(u) else { return }
        // Something shared must not land among private pages.
        if let current, !current.isPrivate, current.url.isEmpty { open(url, in: current); select(current) } else { newTab(url) }
        current?.brought = true
        if url == accountPage, let current { account.tabs.insert(current.id) }
        accountPage = nil
    }

    func back() {
        guard let tab = current else { return }
        // Only a question stands there, over the start page.
        guard !tab.atStart else { return tab.dropAsks() }
        if tab.canGoBack, let page = tab.page {
            tab.dialogs.reset()
            tab.failure = nil
            page.view.goBack()
        } else if let opener = tabs.first(where: { $0.id == tab.opener }) {
            close(tab, undo: false)
            select(opener)
        } else if tab.brought, AppModel.shared.nav.backToTube() {
            // A link under a video: the video is there again.
            close(tab, undo: false)
        } else {
            toStart()
        }
    }

    /// Out of private browsing: the last public tab, or a new one.
    func toPublic() {
        if let last = publicTabs.max(by: { $0.usedAt < $1.usedAt }) { select(last) } else { newTab() }
    }

    /// A tab picked from the others: its page, also when the main page stood over it.
    func pick(_ tab: BrowserTab) {
        if !tab.url.isEmpty { tab.atStart = false }
        select(tab)
    }

    func forward() {
        guard let tab = current else { return }
        if tab.atStart {
            guard !tab.url.isEmpty else { return }
            tab.atStart = false
            wake(tab)
        } else {
            tab.page?.view.goForward()
        }
    }

    /// The start page over the page of this tab.
    func toStart() {
        guard let tab = current else { return }
        tab.page?.view.stopLoading()
        tab.dropAsks()
        tab.atStart = true
        editing = false
        Task { await readRecent() }
    }

    /// The beginning of the browser. The open page stays in its tab and the start page leads back to it.
    func toBeginning() {
        sheet = nil
        overview = false
        editing = false
        if current?.atStart == false { toStart() }
    }

    func reload() {
        guard let tab = current else { return }
        guard let page = tab.page else {
            tab.failure = nil
            tab.crashed = false
            return wake(tab)
        }
        page.again()
    }

    func stop() { current?.page?.view.stopLoading() }

    /// The same address over plain http, after the user agreed.
    func openPlain(_ url: String) {
        guard let current else { return }
        current.typed = false
        open(url, in: current)
    }

    func desktop(_ on: Bool) {
        guard let tab = current else { return }
        tab.desktop = on
        changed()
        guard !tab.atStart, let page = tab.page else { return }
        // Loaded from the address again: sites decide by the first request.
        page.load(tab.url)
    }

    /// A page ended by itself. One nobody looks at loads again when it is shown.
    func crashed(_ tab: BrowserTab) {
        tab.painted = false
        tab.loading = false
        guard tab.id == currentID || !tab.asks.isEmpty else { return tab.sleep() }
        tab.crashed = true
        // The news that the system ended it behind other apps can come after the return. Once, or a page
        // that does crash would load again and again.
        guard let at = cameAt, ProcessInfo.processInfo.systemUptime - at < 5 else { return }
        cameAt = nil
        tab.page?.again()
    }

    /// A load became something else (a download, a question, another app). The tab shows again
    /// what it had; one opened only for this closes.
    func settle(_ tab: BrowserTab) {
        Task {
            guard tabs.contains(where: { $0.id == tab.id }) else { return }
            if tab.painted {
                if let url = tab.page?.view.url?.absoluteString, url != tab.url { tab.url = url }
                if let title = tab.page?.view.title { tab.title = title }
            } else if let opener = tabs.first(where: { $0.id == tab.opener }) {
                let was = currentID == tab.id
                close(tab, undo: false)
                if was { select(opener) }
            } else {
                tab.url = ""
                tab.title = ""
                tab.atStart = true
            }
            changed()
        }
    }

    // ----- windows pages open

    /// `touched`: the user has just touched the page, so it is probably what they want.
    func window(from tab: BrowserTab, url: String, touched: Bool, configuration: WKWebViewConfiguration) -> WKWebView? {
        guard touched || settings?.blockPopups == false, tabs.count < 200 else {
            if !url.isEmpty, tab.blocked.count < 20, !tab.blocked.contains(url) { tab.blocked.append(url) }
            return nil
        }
        let new = BrowserTab(url: url, desktop: tab.desktop, isPrivate: tab.isPrivate)
        new.opener = tab.id
        new.atStart = false
        let at = tabs.firstIndex { $0.id == tab.id } ?? tabs.count - 1
        tabs.insert(new, at: at + 1)
        // The page's own configuration: the two pages may talk to each other.
        let page = attach(new, configuration: configuration)
        select(new)
        return page.view
    }

    func openBlocked() {
        guard let tab = current else { return }
        let list = tab.blocked
        tab.blocked = []
        for url in list { newTab(url, isPrivate: tab.isPrivate, opener: tab, show: url == list.last) }
    }

    // ----- the web view's settings

    private func configuration(isPrivate: Bool) -> WKWebViewConfiguration {
        let c = WKWebViewConfiguration()
        c.websiteDataStore = isPrivate ? secret() : .default()
        c.allowsInlineMediaPlayback = true
        c.allowsPictureInPictureMediaPlayback = true
        // Silent videos may start by themselves, as in Safari; sound waits for a touch.
        c.mediaTypesRequiringUserActionForPlayback = .audio
        c.ignoresViewportScaleLimits = true
        // Every window comes to `window(from:…)`, which knows better what the user wanted.
        c.preferences.javaScriptCanOpenWindowsAutomatically = true
        c.preferences.isElementFullscreenEnabled = true
        let world = WKContentWorld.world(name: PageScript.world)
        c.userContentController.addUserScript(WKUserScript(source: PageScript.source, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: world))
        c.userContentController.add(ears, contentWorld: world, name: PageScript.handler)
        if let rules { c.userContentController.add(rules) }
        return c
    }

    private func secret() -> WKWebsiteDataStore {
        if let privateStore { return privateStore }
        let s = WKWebsiteDataStore.nonPersistent()
        proxy(s)
        privateStore = s
        return s
    }

    /// Settings pages depend on. Called when they change.
    func follow() async {
        guard let core = store.core, let settings = store.settings else { return }
        let sign = "\(settings.mobile.browser.blockAds) \(Self.proxyJSON(settings.json) ?? "")"
        guard sign != follows else { return }
        follows = sign
        proxy(.default())
        if let privateStore { proxy(privateStore) }
        await block(settings.mobile.browser.blockAds, core)
    }

    private func block(_ on: Bool, _ core: Core) async {
        let old = rules
        rules = on ? await Self.compile(core) : nil
        guard old !== rules else { return }
        for tab in tabs {
            guard let c = tab.page?.view.configuration.userContentController else { continue }
            if let old { c.remove(old) }
            if let rules { c.add(rules) }
        }
    }

    private static func compile(_ core: Core) async -> WKContentRuleList? {
        let json = await Task.detached { core.adRulesJson() }.value
        let found: WKContentRuleListStore? = WKContentRuleListStore.default()
        guard let store = found else { return nil }
        // The name says what is in it, so new rules are compiled again and old ones only found.
        let name = "ads-\(json.utf8.reduce(UInt64(5381)) { $0 &* 33 &+ UInt64($1) })"
        if let list = try? await store.contentRuleList(forIdentifier: name) { return list }
        for old in await store.availableIdentifiers() ?? [] where old.hasPrefix("ads-") { try? await store.removeContentRuleList(forIdentifier: old) }
        do {
            return try await store.compileContentRuleList(forIdentifier: name, encodedContentRuleList: json)
        } catch {
            appLog(level: "error", message: "the rules against ads can't be used: \(error)")
            return nil
        }
    }

    nonisolated static func proxyJSON(_ json: String) -> String? {
        guard let all = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
              let proxy = all["proxy"], JSONSerialization.isValidJSONObject(proxy),
              let data = try? JSONSerialization.data(withJSONObject: proxy, options: .sortedKeys) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    nonisolated static func hasProxy(_ proxy: String) -> Bool {
        let p = try? JSONSerialization.jsonObject(with: Data(proxy.utf8)) as? [String: Any]
        return ["http", "socks5"].contains(p?["mode"] as? String ?? "") && !(p?["address"] as? String ?? "").isEmpty
    }

    /// Pages go through the same proxy as downloads.
    private func proxy(_ data: WKWebsiteDataStore) {
        #if !ISIM
        guard let json = store.settings.flatMap({ Self.proxyJSON($0.json) }) else { return }
        data.proxyConfigurations = PageProxy(json).map { [$0.configuration] } ?? []
        #endif
    }

    /// Whether pictures from the page may be loaded once more for the list: never for a private
    /// tab, and not around the proxy.
    func showsPictures(of tab: BrowserTab) -> Bool {
        !tab.isPrivate && !(store.settings.flatMap { Self.proxyJSON($0.json) }.map(Self.hasProxy) ?? true)
    }

    func zoom(_ value: Double) {
        zoom = min(2, max(0.5, value))
        prefs.set(zoom, forKey: "browser.zoom")
        for t in tabs { t.page?.look() }
    }

    func dark(_ on: Bool) {
        darkPages = on
        prefs.set(on, forKey: "browser.dark")
        for t in tabs { t.page?.look() }
    }

    func youtube(_ choice: String) {
        youtube = choice
        prefs.set(choice, forKey: "browser.youtube")
    }

    // ----- questions

    /// A tab opened only for this link closes again, so its questions belong to where it came from.
    private func asker(_ tab: BrowserTab) -> BrowserTab {
        tab.painted ? tab : tabs.first { $0.id == tab.opener } ?? tab
    }

    /// Another app's address. `tapped`: the user tapped that link, so it opens. A page that wants it by
    /// itself asks, once for one touch and not in a circle, and the answer holds for the site.
    func askApp(_ url: URL, tapped: Bool, tab: BrowserTab) {
        let asked = asker(tab)
        let key = (tab.isPrivate ? "private " : "") + asked.host + " " + (url.scheme?.lowercased() ?? "")
        if tapped { return open(app: url) }
        if let known = apps[key] { return known ? open(app: url) : () }
        guard !asked.asks.contains(where: { if case .app = $0.kind { true } else { false } }) else { return }
        let turn = asked.dialogs.ask()
        guard turn.show else { return }
        asked.ask(PageAsk(.app(url), host: asked.host, often: turn.often) { [weak self] answer in
            switch answer {
            case .yes: self?.apps[key] = true; self?.open(app: url)
            case .no: self?.apps[key] = false
            default: break
            }
        })
    }

    /// Which site may open which kind of address in another app; until Prism closes.
    @ObservationIgnored private var apps: [String: Bool] = [:]

    private func open(app url: URL) {
        Task { @MainActor in
            if await !UIApplication.shared.open(url) { notices.say(t("No app on this device opens this link."), icon: "info", tone: .info) }
        }
    }

    /// A page gives a file. Nothing of it comes before the user says so, whatever led to it: a link, a
    /// redirect, a script, an advertisement. More of them at once are one question.
    func offer(_ wish: FileWish, tab: BrowserTab, late: Bool = false) {
        let asked = asker(tab)
        for ask in asked.asks { if case .files(let all) = ask.kind { return all.add(wish) } }
        // `tab`: the touch may have been on a window that is only open for this file.
        let picked = max(asked.page?.view.pickedAt ?? .distantPast, tab.page?.view.pickedAt ?? .distantPast)
        guard asked.files.asks(picked: picked) else {
            if late { return wish.leave() }
            // The word that something was tapped goes its own way and can come a moment after the file.
            return later { [weak self] in self?.offer(wish, tab: tab, late: true) }
        }
        let all = FileWishes(wish)
        asked.ask(PageAsk(.files(all), host: wish.host) { [weak asked] answer in
            if case .take(let data) = answer { return all.list.forEach { $0.take(data) } }
            if case .no = answer { asked?.files.refuse() }
            all.list.forEach { $0.leave() }
        })
    }

    func offer(_ url: String, name: String?, size: UInt64?, tab: BrowserTab) {
        let name = name ?? Self.name(of: url)
        let from = asker(tab)
        offer(FileWish(key: url, name: name, size: size, host: Address.host(url), take: { [weak self] in self?.take(url, from: from, name: name, agreed: $0) }), tab: tab)
    }

    /// A torrent has a question of its own, with the files in it. It comes by itself only for a tap on
    /// a link or a button; a page that starts with it is asked about first, as with any file.
    func offer(torrent url: String, name: String? = nil, size: UInt64? = nil, picked: Bool, tab: BrowserTab, late: Bool = false) {
        let from = asker(tab)
        if picked, from.asks.isEmpty { return take(url, from: from, name: name) }
        if !picked, !late {
            return later { [weak self] in
                self?.offer(torrent: url, name: name, size: size, picked: tab.page?.justPicked ?? false, tab: tab, late: true)
            }
        }
        offer(FileWish(key: url, name: name ?? Self.name(of: url), size: size, host: url.lowercased().hasPrefix("magnet:") ? from.host : Address.host(url), torrent: true, take: { [weak self] _ in
            self?.take(url, from: from, name: name)
        }), tab: tab)
    }

    private func later(_ body: @escaping () -> Void) {
        Task {
            try? await Task.sleep(for: .milliseconds(250))
            body()
        }
    }

    func askMedia(host: String, camera: Bool, microphone: Bool, tab: BrowserTab, reply: @escaping (Bool) -> Void) {
        let key = (tab.isPrivate ? "private " : "") + host + (camera ? " camera" : "") + (microphone ? " microphone" : "")
        if let known = allowed[key] { return reply(known) }
        tab.ask(PageAsk(.media(camera: camera, microphone: microphone), host: host) { [weak self] answer in
            if case .yes = answer { self?.allowed[key] = true; reply(true) } else { self?.allowed[key] = false; reply(false) }
        })
    }

    /// A link to a video on YouTube, from somewhere else, when the user wants them in Prism Tube. Who
    /// hasn't said gets the page, and over it an offer (`offersTube`).
    func wantsTube(_ url: String, tab: BrowserTab) -> Bool {
        guard Address.isYouTube(url), !ofAccount(tab), !Address.isYouTube(tab.painted ? tab.page?.view.url?.absoluteString ?? "" : ""),
              youtube == "tube", store.core?.isVideoPage(url: url) == true else { return false }
        // After the web view has its answer.
        Task { openTube(url) }
        return true
    }

    /// A site with videos the core knows, whichever page of it.
    func hasVideos(_ url: String) -> Bool { store.core?.isVideoPage(url: url) == true }

    /// "Open in Prism Tube" over a video of YouTube, until the user has closed it once.
    func offersTube(_ tab: BrowserTab) -> Bool { youtube == "ask" && !ofAccount(tab) && Address.isYouTube(tab.url) && store.core?.isVideoPage(url: tab.url) == true }

    func openTube(_ url: String? = nil) {
        forTube = url
        leave { [nav] in nav.push(.tube) }
    }

    // ----- sheets

    /// Closes what is open and only then does the next thing: iOS shows one sheet at a time.
    func leave(_ then: @escaping () -> Void) {
        guard sheet != nil else { return then() }
        afterSheet = then
        sheet = nil
    }

    func sheetClosed() {
        let next = afterSheet
        afterSheet = nil
        next?()
    }

    // ----- bookmarks and history

    func visited(_ tab: BrowserTab) async {
        guard let core = store.core, !tab.isPrivate, tab.url.hasPrefix("http") else { return }
        await core.browserVisited(url: tab.url, title: tab.title, private: tab.isPrivate)
        // The start page has it when it is opened, not a moment later.
        await readRecent()
    }

    func bookmark(of url: String) -> Bookmark? {
        let page = Address.page(url)
        return bookmarks.first { $0.url == url || Address.page($0.url) == page }
    }

    func toggleBookmark() async {
        guard let core = store.core, let tab = current, !tab.url.isEmpty else { return }
        if let old = bookmark(of: tab.url) {
            await delete(old)
        } else {
            do {
                bookmarks = try await core.saveBookmark(url: tab.url, title: tab.name, pinned: bookmarks.filter(\.pinned).count < 8, private: tab.isPrivate)
                notices.say(t("Added to bookmarks"), icon: "star")
            } catch {
                notices.fail(error)
            }
        }
    }

    func save(_ b: Bookmark, title: String? = nil, pinned: Bool? = nil) async {
        guard let core = store.core else { return }
        do {
            bookmarks = try await core.saveBookmark(url: b.url, title: title ?? b.title, pinned: pinned ?? b.pinned, private: false)
        } catch {
            notices.fail(error)
        }
    }

    /// The page on screen, on the start page.
    func pin(_ on: Bool) async {
        guard let core = store.core, let tab = current, !tab.url.isEmpty else { return }
        do {
            bookmarks = try await core.saveBookmark(url: bookmark(of: tab.url)?.url ?? tab.url, title: bookmark(of: tab.url)?.title ?? tab.name, pinned: on, private: tab.isPrivate)
            notices.say(on ? t("On the start page") : t("Removed from the start page"), icon: "pin")
        } catch {
            notices.fail(error)
        }
    }

    func delete(_ b: Bookmark) async {
        guard let core = store.core else { return }
        do {
            bookmarks = try await core.deleteBookmark(url: b.url)
        } catch {
            return notices.fail(error)
        }
        notices.undo(t("Removed: {name}", ["name": b.title]), icon: "star") { [weak self] in await self?.save(b) }
    }

    func history(_ query: String, offset: Int) async throws -> [Visit] {
        guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
        return try await core.browserHistory(query: query, limit: 100, offset: UInt32(offset))
    }

    func delete(visit id: Int64) async -> Bool {
        guard let core = store.core else { return false }
        do {
            try await core.deleteVisit(id: id)
            await readRecent()
            return true
        } catch {
            notices.fail(error)
            return false
        }
    }

    /// `online`: with the words of the search engine and the user's own pages. Without them the core
    /// answers at once.
    func suggest(_ input: String, online: Bool = true) async -> [Suggestion] {
        guard let core = store.core else { return [] }
        return await core.browserSuggest(input: input, private: inPrivate || !online)
    }

    // ----- clearing

    enum Trace: String, CaseIterable, Identifiable {
        case history, cookies, cache, tabs
        var id: String { rawValue }
    }

    /// Deletes what browsing has left behind. `since` nil: all of it. Also for Settings.
    func clear(_ what: Set<Trace>, since: Date?) async throws {
        let from = since ?? .distantPast
        var types: Set<String> = []
        let cache: Set<String> = [WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache, WKWebsiteDataTypeOfflineWebApplicationCache, WKWebsiteDataTypeFetchCache]
        if what.contains(.cache) { types.formUnion(cache) }
        if what.contains(.cookies) { types.formUnion(WKWebsiteDataStore.allWebsiteDataTypes().subtracting(cache)) }
        if !types.isEmpty { await WKWebsiteDataStore.default().removeData(ofTypes: types, modifiedSince: from) }
        if what.contains(.tabs) {
            let gone = publicTabs.filter { since == nil || $0.usedAt >= Int64(from.timeIntervalSince1970 * 1000) }
            for tab in gone { close(tab, undo: false) }
        }
        if what.contains(.history) {
            guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
            try await core.clearBrowserHistory(since: since.map { Int64($0.timeIntervalSince1970 * 1000) } ?? 0)
            await readRecent()
        }
        saveNow()
    }

    /// Cookies and everything else one site has stored; it signs out there.
    func clear(site host: String, isPrivate: Bool) async {
        let data = isPrivate ? privateStore ?? .nonPersistent() : .default()
        let types = WKWebsiteDataStore.allWebsiteDataTypes()
        await withCheckedContinuation { done in
            data.fetchDataRecords(ofTypes: types) { all in
                let site = all.filter { host == $0.displayName || host.hasSuffix("." + $0.displayName) }
                data.removeData(ofTypes: types, for: site) { done.resume() }
            }
        }
        allowed = allowed.filter { !$0.key.contains(host) }
        notices.say(t("The site's data is deleted"), icon: "trash")
        current?.page?.view.reload()
    }

    // ----- downloads

    func takesOver(_ url: String, page: String, mime: String?, size: UInt64?) -> Bool {
        store.core?.takesOver(url: url, pageUrl: page.isEmpty ? nil : page, mime: mime, size: size) ?? false
    }

    func finds(on url: String, title: String, links: [PageLink]) async -> [PageFind] {
        let list = (try? await store.run { $0.pageFinds(pageUrl: url, title: title, links: StreamPieces.without(links)) }) ?? []
        return list.map { find in
            var find = find
            if let name = Address.magnet(find.url) { find.name = name }
            return find
        }
    }

    /// What the server needs to give the file to Prism as it would to the page.
    private func session(for url: String, tab: BrowserTab) async -> WebSession {
        var cookies: String?
        if let u = URL(string: url), Address.isWeb(u) {
            let jar = (tab.page?.view.configuration.websiteDataStore ?? (tab.isPrivate ? secret() : .default())).httpCookieStore
            // The sign-in to YouTube stays in the browser: its videos are downloaded without an account.
            if !Address.isYouTube(url) { cookies = Address.cookies(await jar.allCookies(), for: u) }
        }
        return WebSession(cookies: cookies, userAgent: await tab.page?.userAgent, referer: tab.url.isEmpty ? nil : tab.url, private: tab.isPrivate)
    }

    /// The sign-in Prism Browser has for this address now, for downloading again without a page.
    /// Never that of private tabs; nil when there is none.
    static func signIn(for url: String) async -> WebSession? {
        guard let u = URL(string: url), Address.isWeb(u), !Address.isYouTube(url) else { return nil }
        let all = await WKWebsiteDataStore.default().httpCookieStore.allCookies()
        return Address.cookies(all, for: u).map { WebSession(cookies: $0, userAgent: nil, referer: nil, private: false) }
    }

    /// Hands a link to the core. What it needs to know it asks in Prism's own sheet.
    func take(_ url: String, from tab: BrowserTab, name: String? = nil, agreed: MobileAnswer? = nil) {
        Task { await download(url, title: name, from: tab, agreed: agreed) }
    }

    /// The server says it is a torrent, whatever its address looks like ("/get?id=5").
    nonisolated static func isTorrent(mime: String?, name: String?) -> Bool {
        mime?.lowercased() == "application/x-bittorrent" || name?.lowercased().hasSuffix(".torrent") == true
    }

    /// `agreed`: the user has said yes to this very file on the page's card, so nothing more is asked
    /// unless the server wants a sign-in.
    func download(_ url: String, title: String? = nil, from tab: BrowserTab, agreed: MobileAnswer? = nil) async {
        guard let core = store.core else { return notices.fail(Problem(tk("Prism is still starting."), fix: .retry)) }
        // Which of its files are wanted only the user knows, as with one from another app.
        if url.lowercased().hasPrefix("magnet:") { return leave { [nav] in nav.ask(.torrent(source: url)) } }
        asking += 1
        // Said at once, before the page or the server answers.
        let look = Slip.shared.look(title.flatMap { $0.isEmpty ? nil : $0 } ?? Self.name(of: url, tab), url: url, video: core.isVideoPage(url: url))
        defer {
            asking -= 1
            Slip.shared.over(look, url: url)
        }
        do {
            let session = await session(for: url, tab: tab)
            await FileBin.shared.settle()
            var state = try await core.openFromPage(url: url, title: title, session: session, torrentsAsk: true)
            if let agreed {
                if case .asking(.file(let c)) = state, !c.needsAuth, !c.exists, c.problem == nil {
                    let form = FileForm(c)
                    form.data = agreed
                    state = .started(items: [try await form.add(.now, store)])
                }
                // What the core has begun by itself, before it could hear the answer.
                if case .started(let items) = state, agreed != .unsaid { core.answerMobileData(ids: items.map(\.id), yes: agreed == .over) }
            }
            answer(state, url: url, tab: tab)
        } catch {
            notices.fail(error)
        }
    }

    /// What stands on the slip until the real name is known.
    private static func name(of url: String, _ tab: BrowserTab) -> String {
        url == tab.url ? tab.name : name(of: url)
    }

    /// The last part of an address, or the name a magnet carries.
    private static func name(of url: String) -> String {
        if url.lowercased().hasPrefix("magnet:") {
            return Address.magnet(url) ?? t("Torrent")
        }
        let last = URL(string: url)?.lastPathComponent ?? ""
        return last.isEmpty || last == "/" ? Address.host(url) : last
    }

    private func answer(_ state: ShareState, url: String, tab: BrowserTab) {
        switch state {
        case .started(let items): Slip.shared.started(items)
        case .asking(let ask): leave { [nav] in nav.ask(ask) }
        case .already: notices.say(t("Already in your list"), icon: "info", tone: .info)
        case .page(let page):
            notices.say(t("Prism found nothing to download there."), icon: "info", tone: .info)
            if Address.page(page) != Address.page(tab.url), page.hasPrefix("http") { newTab(page, isPrivate: tab.isPrivate, opener: tab) }
        case .failed(let text, let fix, let detail): notices.fail(Problem(text: text, detail: detail, fix: fix))
        case .working, .files: break
        }
    }

    /// Several things from the page at once. One asks as any other; more start right away.
    /// `data`: what was tapped about mobile data.
    func download(_ finds: [PageFind], from tab: BrowserTab, data: MobileAnswer = .unsaid) async {
        if finds.count == 1, let one = finds.first {
            return await download(one.url, title: one.kind == .stream || one.kind == .videoPage ? one.name : nil, from: tab, agreed: data)
        }
        guard let core = store.core, !finds.isEmpty else { return }
        asking += 1
        // Said at once: the servers are asked about the files first.
        let look = Slip.shared.look(t("{count} downloads", ["count": finds.count]), url: finds[0].url)
        defer {
            asking -= 1
            Slip.shared.over(look, url: finds[0].url)
        }
        // A stream or a video's page has to be read first; files only need their addresses.
        let read = finds.filter { $0.kind == .stream || $0.kind == .videoPage }
        let files = finds.filter { $0.kind != .stream && $0.kind != .videoPage }.map(\.url)
        var added = 0
        do {
            if !files.isEmpty {
                let page = tab.url, secret = tab.isPrivate
                // The page's sign-in goes along; the core gives it only to files of the same server.
                let session = await session(for: page, tab: tab)
                await FileBin.shared.settle()
                let batch = try await store.run { $0.batchOpen(urls: files, pageUrl: page, private: secret, session: session) }
                let items = try await core.batchConfirm(id: batch.id, urls: files, saveDir: nil, start: .now, wifiOnly: data == .wait ? true : nil, overMobile: data == .over)
                added += items.count
            }
            // The slip shows them (`Slip.follow`).
            if added == 0 { notices.say(t("Already in your list"), icon: "info", tone: .info) }
        } catch {
            notices.fail(error)
        }
        for find in read { await download(find.url, title: find.name, from: tab, agreed: data) }
    }

    /// A file the web view would save. `url`: an address Prism can ask for itself, so the list gets it
    /// as any other download; without it only the page can give it: made by it, or an answer to a form.
    func keep(_ download: WKDownload, url: String?, picked: Bool, tab: BrowserTab) {
        keeper.keep(download, url: url, picked: picked, page: tab.url, isPrivate: tab.isPrivate, tab: asker(tab))
        settle(tab)
    }

    /// The user wants a file only the page can give; it is on its way now.
    func keeps() { asking += 1 }

    /// `taken`: it was on its way (`keeps`). Without it the page's file failed before anybody was asked.
    func kept(_ file: URL?, name: String, page: String, isPrivate: Bool, taken: Bool, error: (any Error)?) {
        if taken { asking = max(0, asking - 1) }
        guard let core = store.core, let file else {
            if let error, (error as NSError).code != NSURLErrorCancelled {
                notices.fail(Problem(tk("The page didn't give the file. Try it again on the page."), detail: String(describing: error)))
            }
            return
        }
        Task {
            do {
                // What is in it only the user can pick. The page has got it, so a sign-in there counted.
                if Self.isTorrent(mime: nil, name: name) {
                    let kept = try Folders.keep(file)
                    leave { [nav] in nav.ask(.torrent(source: kept.path)) }
                } else {
                    _ = try await core.adoptFetched(file: FetchedFile(url: page, path: file.path, fileName: name, private: isPrivate))
                }
            } catch {
                notices.fail(error)
            }
            try? FileManager.default.removeItem(at: file.deletingLastPathComponent())
        }
    }

    // ----- the menu of a link

    func menu(for on: TouchedElement, tab: BrowserTab) -> [UIMenuElement] {
        func item(_ title: String, _ icon: String, _ run: @escaping () -> Void) -> UIAction {
            UIAction(title: title, image: Glyph.image(icon)) { _ in run() }
        }
        var parts: [UIMenuElement] = []
        if let link = on.link, let url = URL(string: link), Address.isWeb(url) {
            var list = [
                item(t("Open in a new tab"), "plus") { [weak self] in self?.newTab(link, isPrivate: tab.isPrivate, opener: tab) },
                item(t("Open in the background"), "tabs") { [weak self] in
                    self?.newTab(link, isPrivate: tab.isPrivate, opener: tab, show: false)
                    self?.notices.say(t("Opened in a new tab"), icon: "check")
                },
            ]
            if !tab.isPrivate { list.append(item(t("Open in a private tab"), "eye-off") { [weak self] in self?.newTab(link, isPrivate: true) }) }
            parts.append(UIMenu(options: .displayInline, children: [item(t("Download what the link leads to"), "download") { [weak self] in self?.take(link, from: tab) }]))
            parts.append(UIMenu(options: .displayInline, children: list))
            parts.append(UIMenu(options: .displayInline, children: [
                item(t("Copy link"), "copy") { [weak self] in self?.copy(link) },
                item(t("Share link"), "share-up") { [weak self] in self?.share(link) },
            ]))
        }
        if let media = on.media, let url = URL(string: media), Address.isWeb(url) {
            parts.append(UIMenu(options: .displayInline, children: [item(t("Download video"), "video") { [weak self] in self?.take(media, from: tab) }]))
        }
        if let picture = on.picture, let url = URL(string: picture), Address.isWeb(url) {
            parts.append(UIMenu(options: .displayInline, children: [
                item(t("Download picture"), "images") { [weak self] in self?.take(picture, from: tab) },
                item(t("Open picture in a new tab"), "maximize") { [weak self] in self?.newTab(picture, isPrivate: tab.isPrivate, opener: tab) },
                item(t("Copy the picture's address"), "copy") { [weak self] in self?.copy(picture) },
            ]))
        }
        return parts
    }

    func copy(_ link: String) {
        UIPasteboard.general.string = link
        notices.say(t("Link copied"), icon: "copy")
    }

    func share(_ link: String) {
        guard let url = URL(string: link) else { return }
        leave { SharePanel.show([url]) }
    }

    // ----- the account (`AccountPanel`)

    /// The page of the account that is about to come from another part of Prism (`bring`).
    @ObservationIgnored private var accountPage: String?

    /// YouTube or Google's sign-in, in a normal tab.
    func openAccount(_ url: String) {
        sheet = nil
        if let current, !current.isPrivate, current.url.isEmpty {
            account.tabs.insert(current.id)
            open(url, in: current)
        } else {
            account.tabs.insert(newTab(url).id)
        }
    }

    /// The same from Prism Tube; "back" leads there again.
    func openAccount(_ page: GoogleAccount.Page) {
        accountPage = page.url
        AppModel.shared.nav.openPage(page.url)
    }

    /// Opened from its panel, or from a page that was.
    func ofAccount(_ tab: BrowserTab) -> Bool {
        var next: BrowserTab? = tab
        while let t = next {
            if account.tabs.contains(t.id) { return t.url.isEmpty || GoogleAccount.owns(Address.host(t.url)) }
            next = t.opener.flatMap { id in tabs.first { $0.id == id } }
        }
        return false
    }

    func signOut() async {
        // Their pages would write it all back while it is being deleted.
        let open = publicTabs.filter { $0.page != nil && GoogleAccount.owns(Address.host($0.url)) }
        open.forEach { $0.sleep() }
        let data = WKWebsiteDataStore.default(), types = WKWebsiteDataStore.allWebsiteDataTypes()
        await withCheckedContinuation { done in
            data.fetchDataRecords(ofTypes: types) { all in
                data.removeData(ofTypes: types, for: all.filter { GoogleAccount.owns($0.displayName) }) { done.resume() }
            }
        }
        await account.look()
        if let current, open.contains(where: { $0 === current }) { wake(current) }
    }
}
