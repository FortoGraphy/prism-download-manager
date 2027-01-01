import Foundation
import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The app's parts and how they are connected. Views take the parts they need from the
/// environment (`PrismStore`, `Navigation`, `Notices`, `Actions`), not this.
@Observable
final class AppModel {
    static let shared = AppModel()

    let store = PrismStore()
    let nav = Navigation()
    let notices = Notices()
    let actions: Actions

    @ObservationIgnored let background: Background
    @ObservationIgnored let activities: LiveActivities
    @ObservationIgnored let notifier: Notifier
    @ObservationIgnored let inbox: Inbox
    @ObservationIgnored private let monitors: Monitors
    @ObservationIgnored private var hadDownloads = false
    @ObservationIgnored private var place = ""
    @ObservationIgnored private let writing = DispatchQueue(label: "prism.extension", qos: .utility)

    private init() {
        actions = Actions(store: store, notices: notices)
        background = Background(store: store)
        activities = LiveActivities(store: store)
        notifier = Notifier(store: store)
        inbox = Inbox(store: store, actions: actions)
        monitors = Monitors(store: store)
        connect()
    }

    private func connect() {
        background.sleeping = { [activities, nav] in
            nav.saveNow()
            await activities.sleep()
        }
        background.tell = { [notifier] in notifier.paused($0, $1, late: $2) }
        Slip.shared.begins = { [background] in background.begins() }
        background.untell = { [notifier] in notifier.unpaused() }
        background.systemShows = { [activities] in activities.quiet = $0 }
        background.stood = { [notifier, notices, nav, store] why in
            // The card at the top of this screen says it already.
            if KeepOffer.shared.shows(store.settings), nav.tab == .downloads, nav.paths[.downloads]?.isEmpty != false { return }
            Task {
                // First the screen as it was left. A message set before it is drawn isn't seen coming.
                try? await Task.sleep(for: .milliseconds(700))
                await notifier.stood(why, notices)
            }
        }
        notifier.tapped = { [weak self] in self?.open($0) }
        notifier.asking = { [nav, weak self] in
            // One line in the slip of the first download, where it can be read; nothing waits for it.
            for _ in 0..<20 {
                try? await Task.sleep(for: .milliseconds(300))
                guard Slip.shared.canOffer, nav.sheet == nil, nav.cover == nil, BrowserModel.shared.sheet == nil else { continue }
                Slip.shared.bell = { self?.notifier.allowed() }
                return true
            }
            return false
        }
        inbox.adopted = { [weak self] in self?.started([$0]) }
        // A question the user has put away isn't asked again; an answered one is over by itself.
        nav.asked = { [actions, inbox] id in
            if !inbox.answered(id) { actions.done(share: id) }
        }
        inbox.files = { [weak self] in self?.given($0, share: $1) }
        actions.opening = { [nav] in nav.cover = .player($0.id) }
        nav.introduces = { TabIntro.take($0) }
        FileBin.shared.delete = { [actions] in await actions.deleteForGood($0) }
        FileBin.shared.done = { [store] in await Shelf.shared.read(store) }
        notices.fixing = { [nav] fix in
            switch fix {
            case .freeSpace: return { nav.uncover(); nav.push(.screen("storage")) }
            case .networkSettings: return { if let url = URL(string: UIApplication.openSettingsURLString) { await UIApplication.shared.open(url) } }
            default: return nil
            }
        }
    }

    // ----- start

    /// In `didFinishLaunching`: the parts the system needs to find before it is over.
    func launched() {
        // Writing to a connection the other side has closed must be an error, not the end of the app.
        // Python and ffmpeg inside Prism don't take care of it as they would as programs.
        signal(SIGPIPE, SIG_IGN)
        moreFiles()
        LastRun.begin()
        background.register()
        monitors.start()
        followScreen()
        Task { await start() }
    }

    /// iOS lets an app have 256 files and connections open. A torrent with its peers, a few downloads in
    /// parts and a web page need more; past that nothing opens any more, not even the list.
    private func moreFiles() {
        var limit = rlimit()
        guard getrlimit(RLIMIT_NOFILE, &limit) == 0, limit.rlim_cur < 4096 else { return }
        limit.rlim_cur = min(limit.rlim_max, 4096)
        _ = setrlimit(RLIMIT_NOFILE, &limit)
    }

    /// The system's own notifications, not `scenePhase`: when phases follow each other quickly,
    /// SwiftUI reports only the last one, and the moment before Prism leaves is the one that counts.
    private func followScreen() {
        func on(_ name: Notification.Name, _ run: @escaping @MainActor @Sendable () -> Void) {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { _ in OnMain.run(run) }
        }
        on(UIApplication.didBecomeActiveNotification) { [weak self] in
            LastRun.front(true)
            self?.store.seen(true)
            self?.came()
        }
        on(UIApplication.willResignActiveNotification) { [background, activities] in
            LastRun.front(false)
            background.leaving()
            activities.leaving()
        }
        on(UIApplication.didReceiveMemoryWarningNotification) { LastRun.step("the system is short of memory") }
        followPlaces()
        on(UIApplication.didEnterBackgroundNotification) { [background, nav, store] in
            background.left()
            store.seen(false)
            nav.saveNow()
            // Nobody sees the offer of Undo any more, and iOS may not let Prism do it later.
            background.last(FileBin.shared.finish())
            background.last(Cleared.shared.finish())
        }
    }

    /// Where the user is, for `LastRun`. Only the kind of a place, never what is in it.
    private func followPlaces() {
        let here = withObservationTracking {
            var words = [nav.tab.rawValue]
            for r in nav.paths[nav.tab] ?? [] {
                switch r {
                case .settings(let part): words.append("settings " + part)
                case .screen(let id): words.append(id)
                case .tube: words.append("tube")
                case .downloads: words.append("all downloads")
                case .files(let kind): words.append("files " + kind)
                }
            }
            for id in [nav.cover?.id, nav.sheet?.id].compactMap(\.self) { words.append(String(id.prefix { $0 != "." })) }
            return words.joined(separator: " > ")
        } onChange: { [weak self] in
            Task { @MainActor in self?.followPlaces() }
        }
        if here != place { LastRun.step("screen: " + here) }
        place = here
    }

    private func came() {
        notifier.clear()
        monitors.tell()
        inbox.take()
        Task {
            await background.back()
            // One Prism found on the lock screen may be over by now.
            activities.follow(store.activity)
            // The last reminder may have come meanwhile; now it is the next one's turn.
            await ScheduleReminder.renew(store)
        }
    }

    func start() async {
        do {
            try Folders.prepare()
        } catch {
            // The core says the same with the right words when it can't write there.
            appLog(level: "error", message: "the folders can't be made: \(error)")
        }
        // Before the core: what happens in its first second must not be missed.
        listen()
        await store.start(.here())
        guard let core = store.core else { return }
        LastRun.step("the core runs")
        nav.goOn(store.items)
        LastRun.listen()
        // It says so once; what happened stays in Settings › Diagnostics.
        if LastRun.tell() {
            notices.offer(t("Prism ended unexpectedly last time."), icon: "warning", tone: .warning, button: t("What happened")) { [nav] in
                nav.open(settings: "advanced")
                nav.push(.screen("diagnostics"))
            }
        }
        follow(store.settings)
        monitors.tell()
        inbox.start()
        await SystemDownloads.shared.connect(core) { [weak store] id, done in
            Task { @MainActor in store?.system(id, done) }
        } trouble: { [weak notices] error in
            Task { @MainActor in notices?.fail(error) }
        }
        // `came` was here before the core. What the system has hardly started is faster here.
        if UIApplication.shared.applicationState == .active { await background.back() }
    }

    /// What happens with downloads, for the parts that don't draw.
    private func listen() {
        // Not through `events()`: with a busy main thread that would fall behind, and what is done
        // here (background time, the lock screen) has to be about now.
        store.heard = { [weak self] in self?.hear($0) }
    }

    private func hear(_ e: Event) {
        switch e {
        case .settingsChanged(let s): follow(s)
        case .activity:
            // The store's own: without the pace of what only waits for its next try.
            let a = store.activity
            background.follow(a)
            activities.follow(a)
            ScreenLight.downloads = a.downloading > 0 && store.settings?.mobile.battery.keepScreenOn ?? false
            if a.downloading > 0 {
                if !hadDownloads { notifier.firstDownload() }
                hadDownloads = true
                Task { await background.giveAway() }
            } else {
                hadDownloads = false
            }
        case .itemsAdded: Haptics.shared.play(.added)
        case .message(let text, let detail):
            notices.say([t(text), detail].compactMap(\.self).joined(separator: "\n"), icon: "info", tone: .warning)
        case .openFile(let id, let path):
            // "Open finished files", but never over something the user is doing. A small file is here
            // before the sheet it was added in has gone, and nothing opens over a closing sheet.
            Task { [nav, store] in
                try? await Task.sleep(for: .milliseconds(700))
                guard UIApplication.shared.applicationState == .active, nav.sheet == nil, nav.cover == nil else { return }
                nav.cover = .player(store.item(id) == nil ? path : id)
            }
        // Not over a video or music in Prism: a sound of its own would take the audio away from it.
        case .playSound(let kind): if !Player.shared.isOn { Sounds.shared.play(kind, store.settings?.sounds) }
        case .queuesChanged: Task { [store] in await ScheduleReminder.renew(store) }
        case .completed(let item):
            Haptics.shared.play(.completed)
            copyToPhotos(item)
        case .share(let update): answer(update)
        default: break
        }
        notifier.hear(e)
    }

    /// "Save to Photos" in Settings: a copy of what has just finished.
    private func copyToPhotos(_ item: Item) {
        let what = store.settings?.mobile.saveToGallery ?? .off
        guard what == .media || what == .images && item.tint == "type-image", PhotoSaver.takes(item) else { return }
        Task { await actions.attempt { try await PhotoSaver.save(item.file, video: item.tint == "type-video") } }
    }

    /// Settings the app itself acts on.
    private func follow(_ s: AppSettings?) {
        guard let s else { return }
        Language.shared.use(s.language)
        Haptics.shared.enabled = s.mobile.haptics
        background.settings(s.mobile)
        // Found without it: there is nothing to offer any more, also when it is turned off again.
        if s.mobile.background.keepAwake { KeepOffer.shared.close() }
        Task { [store] in await ScheduleReminder.renew(store) }
        var p = SharedPrefs()
        p.language = s.language
        p.theme = switch s.theme {
        case .system: "system"
        case .dark: "dark"
        case .light: "light"
        }
        p.accent = s.accent
        p.customAccent = s.customAccent
        p.scale = Double(s.uiScale) / 100
        p.reduceMotion = s.motion == .reduced
        p.mobileData = s.mobile.network.policy == .always
        p.hideNames = s.mobile.notify.hideNames
        p.notifications = s.notifications
        // One after another: the last change must be the last one written.
        writing.async { [p] in p.save() }
        if !s.onboardingDone, nav.cover == nil { nav.cover = .onboarding }
    }

    // ----- links and shared things

    /// An address or a file another app opens in Prism. It may come from anybody, so nothing
    /// begins by itself: it leads to a screen, or to a sheet where the user says yes.
    func open(_ url: URL) {
        if url.isFileURL {
            Task {
                do {
                    // Another app's file can be somewhere slow, or still in iCloud.
                    given([try await Task.detached(priority: .userInitiated) { try Folders.keep(url) }.value])
                } catch {
                    notices.fail(Problem(tk("The file can't be read."), detail: String(describing: error)))
                }
            }
        } else if url.scheme?.lowercased() == "magnet" {
            nav.ask(.torrent(source: url.absoluteString))
        } else if let link = PrismLink(url) {
            open(link)
        }
    }

    func open(_ link: PrismLink) {
        switch link {
        case .inbox:
            background.expect()
            inbox.take()
        case .shared(let link):
            background.expect()
            inbox.take()
            // Usually it was in the inbox and all is done. Without the App Group only this address is here;
            // without the proof in it anybody may have written it, so it is only offered.
            if inbox.knows(link.id) { return }
            if link.text.isEmpty {
                notices.fail(Problem(tk("This copy of Prism was signed without shared storage. Choose Save to Files and the Prism folder instead.")))
            } else if link.genuine() { inbox.take(link) } else { open(.add(link.text)) }
        case .add(let text): nav.offer(text)
        case .item(let id): if store.item(id) != nil || store.phase != .ready { nav.show(item: id) }
        case .downloads: nav.go(.downloads)
        case .files: nav.go(.files)
        case .browser(let url):
            if let url { nav.openPage(url) } else { nav.go(.browser) }
        case .send(let address):
            nav.go(.send)
            // Only offered: anybody can write such a link.
            if let address { SendDesk.shared.offered = address }
        case .settings(let part): nav.open(settings: part)
        }
    }

    private func given(_ files: [URL], share: String? = nil) {
        if files.count == 1, let one = files.first, one.pathExtension.lowercased() == "torrent" {
            nav.ask(.torrent(source: one.path), share: share)
        } else {
            // Those from before are still waiting there.
            nav.given += files.filter { !nav.given.contains($0) }
            nav.go(.send)
        }
    }

    /// What became of something shared, pasted or opened. It comes as an event also for the calls
    /// of this app, so what was left from an earlier run is answered in the same way.
    func answer(_ share: ShareUpdate) {
        switch share.state {
        case .working: break
        case .started(let items): started(items)
        case .asking(let ask): nav.ask(ask, share: share.id)
        case .already(let item):
            nav.show(item: item.id)
            notices.say(t("Already in your list"), icon: "info", tone: .info)
        case .page(let url):
            nav.openPage(url)
            actions.done(share: share.id)
        case .files(let paths):
            given(paths.map { URL(fileURLWithPath: $0) })
            actions.done(share: share.id)
        case .failed: actions.failed(share)
        }
    }

    private func started(_ items: [Item]) {
        nav.added = items
    }
}
