import PrismCore
import PrismShared
import SwiftUI

/// The one button of a download: pause, go on, try again, open or put back.
struct MainActionButton: View {
    @Held var item: Item
    @Environment(PrismStore.self) private var store
    @Environment(Notices.self) private var notices
    @Environment(Actions.self) private var actions

    var body: some View {
        let action = item.mainAction
        IconButton(action == .open ? item.openIcon : action.icon, "\(action.title): \(item.title)", kind: .accent) { await actions.main(item) }
            .accessibilityIdentifier("item.\(item.id).action")
    }
}

extension PrismStore {
    /// Settings let nothing use mobile data; no yes to one download changes that.
    var onlyWifi: Bool { settings?.mobile.network.policy == .wifiOnly }

    /// The button of a download that waits for Wi-Fi: it goes now, or to the only place that lets it.
    var wifiButton: (title: String, icon: String) {
        onlyWifi ? (t("Mobile data settings"), "settings") : (t("Download now over mobile data"), "cellular")
    }
}

extension Item {
    /// Its switch "Wi-Fi only" is on, by itself or because Settings say so.
    nonisolated var keptToWifi: Bool { wifiOnly || wifiBySettings }

    /// What stands under that switch.
    nonisolated func wifiNote(all: Bool) -> String {
        if all { return t("On for all downloads in Settings › Mobile data & battery.") }
        if wifiBySettings, !wifiOnly { return t("On for all torrents in Settings › Mobile data & battery.") }
        return t("It waits when you are on mobile data.")
    }

    /// It runs, but nothing of it is here yet: the site or the server is only being asked.
    nonisolated func looks(_ p: Progress?) -> Bool {
        status.isActive && hold == nil && downloaded == 0 && (p?.downloaded ?? 0) == 0 && (p?.status ?? status) != .downloading
    }

    /// What is said about it then, the same on the slip and in the list. nil: it's further.
    nonisolated func asked(_ p: Progress?) -> String? {
        // Asked once already, without an answer: the line under it says that it tries again.
        guard looks(p), (p?.status ?? status) != .retrying else { return nil }
        return kind == .video ? t("Finding the video…") : size == nil ? t("Finding out what it is…") : t("Connecting")
    }

    /// Its state in a word, with that sentence when it is only being asked about.
    nonisolated func state(_ p: Progress?) -> StatusLook {
        asked(p).map { StatusLook(title: $0, icon: "status-waiting", tone: .accent) } ?? look(p)
    }

    /// The second line of a row.
    nonisolated func line(_ p: Progress?, at now: Date? = .now) -> String { asked(p) ?? facts(p, at: now) }

    /// The sign of "Open" for this kind of file: what plays has a play sign, everything else opens.
    nonisolated var openIcon: String {
        if tint == "type-video" || tint == "type-audio" { return "play" }
        return kind == .torrent ? "folder-open" : "open-file"
    }
}

/// The second line of a running download, always on one line: what doesn't fit is left out.
struct FactsLine: View {
    let item: Item
    let progress: Progress?
    var now = Date.now
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        if item.asked(progress) == nil, let lines = item.pieces(progress, at: now)?.lines, lines.count > 1 {
            ViewThatFits(in: .horizontal) { ForEach(lines, id: \.self) { Text($0).lineLimit(1) } }
        } else {
            // Its end is what counts there ("Trying again in 12 s"), so the largest letters go smaller first.
            Text(item.line(progress, at: now)).lineLimit(item.status.isActive ? 1 : letters.isAccessibilitySize ? 8 : 4)
                .minimumScaleFactor(item.status.isActive && letters.isAccessibilitySize ? 0.55 : 1)
        }
    }
}

/// The one thing a download that has stopped wants from the user, by its name.
struct RepairButton: View {
    let item: Item
    let job: (ItemJob.Kind, [Item]) -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        // With the largest letters it is wider than the row: there it breaks.
        let large = letters.isAccessibilitySize
        ActionButton(item.wants(store).title, kind: .secondary, small: true) { await actions.solve(item, nav: nav, job: job) }
            .fixedSize(horizontal: !large, vertical: true)
            .accessibilityLabel("\(item.wants(store).title): \(item.title)")
            .accessibilityIdentifier("item.\(item.id).action")
    }
}

extension Item {
    /// What solves it, as a button. Only for those that need the user (`needsUser`).
    func wants(_ store: PrismStore) -> (title: String, icon: String) {
        if status == .completed { return (t("Enter password"), "lock") }
        if hold == .wifi { return store.onlyWifi ? (t("Mobile data settings"), "settings") : (t("Download now"), "cellular") }
        return help ?? (t("Try again"), "retry")
    }
}

extension Actions {
    func solve(_ item: Item, nav: Navigation, job: (ItemJob.Kind, [Item]) -> Void) async {
        if item.status == .completed { return job(.archivePassword, [item]) }
        if item.hold == .wifi { return await overMobileData(item.id, nav: nav) }
        await repair(item, nav: nav, job: job)
    }
}

/// What the app does with downloads, in one place, so every screen does it the same way.
@Observable
final class Actions {
    @ObservationIgnored let store: PrismStore
    @ObservationIgnored let notices: Notices
    @ObservationIgnored private let system: SystemDownloads
    @ObservationIgnored private let told: ToldShares
    /// Opens a finished file; the shell sends it to the player or to the system.
    @ObservationIgnored var opening: (Item) -> Void = { _ in }

    init(store: PrismStore, notices: Notices, system: SystemDownloads = .shared, told: ToldShares = ToldShares()) {
        self.store = store
        self.notices = notices
        self.system = system
        self.told = told
    }

    /// Runs something and says when it doesn't work. True when it did.
    @discardableResult
    func attempt(_ body: () async throws -> Void) async -> Bool {
        do {
            try await body()
            return true
        } catch {
            notices.fail(error)
            return false
        }
    }

    func main(_ item: Item) async {
        switch item.mainAction {
        case .pause: await pause([item.id])
        case .start, .retry: await start([item.id])
        case .open: opening(item)
        case .restore: await restore([item.id])
        case .remove: await delete([item.id], files: false)
        }
    }

    func start(_ ids: [String]) async {
        // What the system has is running already; starting it means taking it back.
        await ours(ids) { await attempt { try await store.run { $0.startItems(ids: ids) } } }
    }

    func pause(_ ids: [String]) async {
        let links = ids.compactMap { store.item($0) }.filter { $0.isLink && $0.hold == nil && !$0.url.isEmpty }
        await ours(ids) { await attempt { try await store.run { $0.pauseItems(ids: ids) } } }
        guard !links.isEmpty else { return }
        // A link that is only being read can't stand still: the core has let it go. Not one that has become
        // a download in this very moment.
        try? await Task.sleep(for: .milliseconds(300))
        let gone = links.filter { store.item($0.id) == nil }
        if !gone.isEmpty { offer(gone.map(\.id), gone) }
    }

    /// "Download it now after all": the answer that was a no before. For a torrent it counts more than
    /// "Torrents only on Wi-Fi". Where nothing may use mobile data, only Settings can change that.
    func overMobileData(_ id: String, nav: Navigation) async { await overMobileData([id], nav: nav) }

    func overMobileData(_ ids: [String], nav: Navigation) async {
        if store.onlyWifi { return nav.open(settings: "mobile") }
        if await attempt({ try await store.run { $0.answerMobileData(ids: ids, yes: true) } }) { store.answered(ids) }
    }

    /// The switch "Wi-Fi only" of one download. Turned off for a torrent that Settings keep to Wi-Fi, it
    /// is the same yes, and it lasts.
    func keep(_ item: Item, toWifi on: Bool, nav: Navigation) async {
        if on || item.wifiOnly { guard await change(item, .with { $0.wifiOnly = on }) else { return } }
        if !on, item.wifiBySettings { await overMobileData(item.id, nav: nav) }
    }

    func pauseAll() async {
        await ours(store.items.map(\.id)) { await attempt { try await store.run { $0.pauseAll() } } }
    }

    func startAll() async { await attempt { try await store.run { $0.resumeAll() } } }

    /// Into the trash, with a way back. `files`: the downloaded files too. `forGood`: past the
    /// trash; ask before that.
    func delete(_ ids: [String], files: Bool, forGood: Bool = false) async {
        guard let core = store.core else { return }
        let links = forGood ? [] : ids.compactMap { store.item($0) }.filter { $0.isLink && !$0.url.isEmpty }
        // The core knows whether it can all come back: not without the trash, nor deleted files.
        var undo = false
        var gone = false
        await ours(ids, drop: forGood) {
            gone = await attempt { undo = try await core.deleteItems(ids: ids, deleteFiles: files, permanent: forGood) }
        }
        guard gone else { return }
        guard undo || !links.isEmpty && links.count == ids.count else { return notices.say(t("Removed {count} downloads", ["count": ids.count]), icon: "trash", tone: .info) }
        offer(ids, links)
    }

    /// What was only a link so far has nothing in the trash: when the core doesn't bring it back, it comes as if
    /// it was shared again.
    private func offer(_ ids: [String], _ links: [Item]) {
        notices.undo(t("Removed {count} downloads", ["count": ids.count])) { [weak self] in
            await self?.restore(ids)
            guard !links.isEmpty else { return }
            try? await Task.sleep(for: .milliseconds(300))
            for l in links where self?.store.item(l.id) == nil { await self?.add(l.url) }
        }
    }

    /// Taking downloads off the list, the same from every place: at once, with a way back. Asked is only
    /// what couldn't come back, or somebody who wants to be asked (Settings). `files`: those of the
    /// finished ones go too, for good when Undo isn't offered any more.
    func remove(_ items: [Item], files: Bool = false, job: (ItemJob.Kind, [Item]) -> Void) async {
        if files {
            let gone = items.compactMap(LibraryFile.init(of:)), ids = Set(gone.compactMap(\.itemId))
            guard !gone.isEmpty else { return await remove(items, job: job) }
            let rest = items.map(\.id).filter { !ids.contains($0) }
            if !rest.isEmpty { await ours(rest) { await attempt { _ = try await core().deleteItems(ids: rest, deleteFiles: false, permanent: false) } } }
            return delete(files: gone, also: rest)
        }
        guard !items.contains(where: \.trashed), store.settings?.confirmDelete == false, store.settings?.useTrash == true else { return job(.delete, items) }
        await delete(items.map(\.id), files: false)
    }

    func restore(_ ids: [String]) async { await attempt { try await store.run { $0.restoreItems(ids: ids) } } }

    /// Text or a link from anywhere in the app, as if it had been shared to Prism. What it became
    /// is shown by the app itself (`AppModel.answer`): a message, or the sheet with a question.
    /// The answer comes back too, for a screen that wants to close or go on.
    @discardableResult
    func add(_ text: String, title: String? = nil) async -> ShareState? {
        guard let core = store.core else {
            notices.fail(Problem(tk("Prism is still starting."), fix: .retry))
            return nil
        }
        let before = told.said
        await FileBin.shared.settle()
        do {
            let share = try await core.share(text: text, title: title)
            failed(share, since: before)
            return share.state
        } catch {
            notices.fail(error)
            return nil
        }
    }

    /// The user is done with something shared: they put it away, or saw what became of it.
    func done(share id: String) {
        guard let core = store.core else { return }
        Task.detached(priority: .utility) { core.shareDone(id: id) }
    }

    func retry(share id: String) async {
        let before = told.said
        if let share = await store.core?.shareRetry(id: id) { failed(share, since: before) }
    }

    /// Says that a shared link couldn't be read. It also stays on the home screen until the user tries again or
    /// puts it away. `since`: the user has asked for it (`ToldShares.say`).
    func failed(_ share: ShareUpdate, since: Int? = nil) {
        guard case .failed(let text, let fix, _) = share.state, told.say(share.id, since: since) else { return }
        notices.fail(Problem(text: text, fix: fix))
    }

    /// `change` with downloads the core has for sure: it leaves out those the system has, and a
    /// pause would be lost without a word.
    func ours(_ ids: [String], drop: Bool = false, _ change: () async -> Void) async {
        system.keep(ids)
        defer { system.free(ids) }
        let theirs = ids.filter { store.item($0)?.hold == .system || system.has($0) }
        await withTaskGroup(of: Void.self) { [system] group in
            for id in theirs { group.addTask { await system.stop(id, drop: drop) } }
        }
        await change()
    }
}
