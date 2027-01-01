import BackgroundTasks
import Foundation
import PrismCore
import PrismShared
import UIKit

/// Keeps downloads going when Prism leaves the screen, with what the system allows:
///
/// 1. iOS 26 and newer: a continued processing task. The core just goes on, and the system shows
///    its progress and a stop button. It can only be asked for while Prism is on the screen.
/// 2. Otherwise, and when the system ends that task: plain files go to the background session
///    (`SystemDownloads`), the rest waits for the next opening, and the user is told so once.
/// 3. Now and then the system starts Prism for a short while; then it goes on with what waits.
/// 4. With "Keep going with the screen off" Prism plays silence from the leaving on, and isn't put to
///    sleep whatever becomes of 1 (`Silence`; not in a build for a store).
///
/// When to ask, how long to wait for a lost connection and when to tell decides `Stay`; what the
/// system hears about the progress counts `Course`. "In the background" in Settings chooses: `auto`
/// as above, `system` gives plain files to the system from the start, `appOnly` does nothing of it.
///
/// Every step writes a line that begins with "background:" (Settings › Diagnostics), without names.
final class Background {
    private let store: PrismStore
    private var stay = Stay()
    private var course = Course()
    private var task: BGTask?
    /// One that is just being given back: until then the system can still end it.
    private var returning: Loan?
    /// The request the system has; another one's task isn't ours any more.
    private var request: String?
    private var since: TimeInterval = 0
    private var leftAt: TimeInterval = 0
    private var ticking: Task<Void, Never>?
    private var looked: TimeInterval = 0
    private var counted: [Int] = []
    private var titled: (at: TimeInterval, text: String) = (0, "")
    /// The hand-over that is going on; closed, it gives the system nothing more.
    private var gate: Locked<Bool>?
    private var giving = false
    /// Files the system got while Prism wasn't on the screen: it takes its time with those.
    private var late = 0
    /// What the user expects to go on stands since Prism went to sleep.
    private var stopped: Stay.Reason?
    /// The system could have put Prism to sleep since the leaving.
    private var slept = false
    private let start = ContinuousClock.now

    /// The app goes to sleep.
    var sleeping: () async -> Void = {}
    /// Somebody else shows the progress.
    var systemShows: (Bool) -> Void = { _ in }
    /// One notification about what stopped: why, what, and how many files the system goes on with.
    var tell: (Stay.Reason, [Item], Int) async -> Void = { _, _, _ in }
    var untell: () -> Void = {}
    /// Back on the screen after something had stood still, and it goes on.
    var stood: (Stay.Reason) -> Void = { _ in }

    init(store: PrismStore) {
        self.store = store
        #if !PRISM_STORE
        Silence.shared.lost = { [weak self] in self?.silenced($0) }
        Silence.shared.free = { [weak self] in self?.quietAgain() }
        #endif
    }

    private var mode: BackgroundMode { store.settings?.mobile.background.mode ?? .auto }

    /// Something keeps Prism awake behind other apps.
    private var held: Bool { task != nil || stay.plays }

    // Sideloading changes the app's ID, and these must begin with the one it really has. Info.plist
    // lists them under the ID from the build; when a tool changes only the ID, the system refuses
    // and way 2 takes over.
    static var refreshID: String { AppFiles.bundleID + ".refresh" }
    static var nightID: String { AppFiles.bundleID + ".download" }

    /// What Info.plist really allows, for Diagnostics.
    static let permitted = (Bundle.main.object(forInfoDictionaryKey: "BGTaskSchedulerPermittedIdentifiers") as? [String])?.contains(refreshID) ?? false

    /// Before the app has finished launching: later the system refuses it.
    func register() {
        // For its short tasks and for finished files the system starts Prism where nobody sees it.
        SystemDownloads.shared.behind(away)
        // The system refuses an ID that isn't in Info.plist.
        guard Self.permitted else { return Self.log("the names of its tasks aren't in this signature") }
        for id in [Self.refreshID, Self.nightID] {
            BGTaskScheduler.shared.register(forTaskWithIdentifier: id, using: .main) { [weak self] task in
                MainActor.assumeIsolated { self?.awake(task) }
            }
        }
    }

    nonisolated private static func log(_ text: String) { appLog(level: "info", message: "background: " + text) }

    /// Seconds, also those the phone slept.
    private var now: TimeInterval { (ContinuousClock.now - start) / .seconds(1) }

    // ----- what there is to do

    /// The list learns that the system has one only a moment after it has.
    private var mine: [Item] { Work.mine(store.items).filter { !SystemDownloads.shared.has($0.id) } }

    /// Seeding doesn't count: it has no end, and the phone would be awake for hours for others.
    private func work(_ mine: [Item]) -> Work {
        let sharing = store.shares.contains { if case .working = $0.state { true } else { false } }
        let media = store.mediaJobs.contains { [.queued, .preparing, .running].contains($0.state) }
        // Since the leaving, or in the minute before it.
        let from = (stay.away ? leftAt : now) - Stay.recent
        ran = ran.filter { $0.value >= from }
        for i in mine where i.hold == nil { ran[i.id] = now }
        // Tapped in the browser: until its server or the page has answered, the list has nothing of it.
        let begins = !Slip.shared.asking.isEmpty
        let sent = SendDesk.shared.active
        arrivals.look(Arrivals.parts(mine, { store.live($0).progress }, jobs: store.mediaJobs, sent: sent)) { store.item($0)?.status == .completed }
        return Work(mine: mine, works: sharing || media || begins || !sent.isEmpty, bytes: store.activity.done, came: arrivals.count, system: inSystem.count, ran: Set(ran.keys))
    }

    /// What has really come since the last look.
    private var arrivals = Arrivals()

    /// When Prism saw each of them run the last time.
    private var ran: [String: TimeInterval] = [:]

    private var inSystem: [Item] { store.items.filter { !$0.trashed && ($0.hold == .system || SystemDownloads.shared.has($0.id)) } }

    /// Only Prism can download it, as far as anybody knows before the core is asked to let go of it.
    private func only(_ i: Item) -> Bool { i.kind != .http || i.resumable == false || !SystemDownloads.shared.takes(i.id) }

    /// `left`: the system had its choice, and this is what it didn't take.
    private func may(_ mine: [Item], _ w: Work, left: Bool = false) -> Bool {
        guard #available(iOS 26, *), Self.permitted, UIApplication.shared.applicationState != .background else { return false }
        switch mode {
        case .auto: return true
        // Plain files are the system's matter there.
        case .system: return left || w.works || mine.contains(where: only)
        case .appOnly: return false
        }
    }

    /// Called with every change of what runs, several times a second.
    func follow(_ a: Activity) {
        // Its numbers change with every packet; what is decided here is about seconds.
        let counts = [a.downloading, a.queued, a.waiting].map(Int.init) + [a.needsBackground ? 1 : 0]
        guard counts != counted || now - looked >= 1 else { return }
        counted = counts
        look()
    }

    /// Settings now and as they were: what the system has was given to it under the old ones.
    func settings(_ s: Mobile) {
        let data = switch s.network.policy {
        case .always: 2
        case .ask: 1
        case .wifiOnly: 0
        }
        defer { said = (s.background.mode, data) }
        guard let said else { return }
        let open = s.background.mode == .appOnly && said.mode != .appOnly
        if open { onlyOpen() }
        // "Through the system" is off again: on the screen everything is Prism's.
        if s.background.mode == .auto, said.mode == .system, !away { Task { await SystemDownloads.shared.takeBack() } }
        // The core decides about each again, as if it was just added.
        if open || data < said.data { Task { await SystemDownloads.shared.letGo { open || $0.metered } } }
    }

    private var said: (mode: BackgroundMode, data: Int)?

    /// "Only while Prism is open" from now on: whatever was asked for before is taken back.
    private func onlyOpen() {
        withdraw()
        stay.off()
        hush()
        gate?.withLock { $0 = false }
        if Self.permitted { for id in [Self.refreshID, Self.nightID] { BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: id) } }
        guard let task else { return }
        Self.log("the task is given back after \(length): only while Prism is open")
        self.task = nil
        task.setTaskCompleted(success: true)
        systemShows(false)
    }

    /// Something the user has just shared is on its way into the list. They may be gone in a second,
    /// and later nobody can ask for time any more.
    func expect() {
        stay.expect(at: now)
        look()
    }

    /// A download was tapped and is only being asked about. That can take seconds, and whoever leaves in
    /// them expects it to go on: the time for it has to be asked for now.
    func begins() { look() }

    private func look() {
        looked = now
        let mine = mine, w = work(mine)
        play(w)
        let dried = stay.dried, acts = stay.look(w, at: now, may: may(mine, w))
        if stay.dried, !dried { Self.log("nothing has come for \(Int(Stay.ceiling / 60)) minutes, the silence ends") }
        if let task { report(mine, w, to: task) }
        perform(acts)
        // Nothing may come from the core for a while, and time matters too.
        guard ticking == nil, stay.phase != .none || stay.plays || !stay.away && w.any && !stay.never && mode != .appOnly else { return }
        ticking = Task {
            try? await Task.sleep(for: .seconds(5), tolerance: .seconds(1))
            ticking = nil
            // Always, also right after news: while nothing runs none come, and with a tick skipped
            // here nobody would look again.
            look()
        }
    }

    private func perform(_ acts: [Stay.Act]) {
        for (at, act) in acts.enumerated() {
            switch act {
            case .ask: ask()
            case .withdraw: withdraw()
            case .handOver, .tell, .finish: return end(Array(acts[at...]))
            }
        }
    }

    /// The slower ones, one after another, before the system may put the app to sleep.
    private func end(_ acts: [Stay.Act]) {
        var old: Loan?
        if acts.contains(where: { if case .finish = $0 { true } else { false } }), let task {
            old = Loan(task, says: acts.lazy.compactMap { if case .tell(let why) = $0 { why } else { nil } }.first)
            (self.task, returning) = (nil, old)
        }
        let time = Grace()
        Task {
            await carry(acts, old)
            time.end()
        }
    }

    /// `hurry`: the system waits for the end of it.
    private func carry(_ acts: [Stay.Act], _ old: Loan?, hurry: Bool = false) async {
        for act in acts {
            switch act {
            case .handOver: await handOver(hurry: hurry || acts.count > 1)
            case .tell(let why):
                // It can have been said when the system ended the task, and a new one can be here.
                if let old { if old.word() != nil { await say(why) } } else if task == nil { await say(why) }
            case .finish(let why):
                Self.log(old == nil ? "nothing is left to stay awake for (\(why.rawValue)), \(Int(now - leftAt)) s after leaving" : "the task is given back after \(length) (\(why.rawValue)), at \(percent)")
                if let old, old.open { lastTitle(old.task, why) }
                if away { await asleep([.done, .handed].contains(why) ? nil : why) }
                old?.giveBack(true)
                if returning === old { returning = nil }
                // Meanwhile the user can have been back and left again.
                if !stay.plays { hush() }
                // The user can be back meanwhile, with a new task.
                if task == nil { systemShows(false) }
            default: break
            }
        }
    }

    /// What the system's entry says at the end.
    private func lastTitle(_ task: BGTask, _ why: Stay.Reason) {
        switch why {
        case .done: complete(task)
        // Not finished, and it must not look so.
        case .handed: title(task, t("The system is downloading it"), what(inSystem))
        default:
            let words = Notifier.words(why)
            title(task, words.title, words.next)
        }
    }

    private func say(_ why: Stay.Reason) async {
        let left = mine
        Self.log("stopped (\(why.rawValue)): \(left.count) wait for Prism, the system has \(inSystem.count), \(late) of them given late")
        guard mode != .appOnly, !left.isEmpty || late > 0 else { return }
        await tell(why, left, late)
    }

    /// A task of the system's that has to be given back, exactly once, whoever comes first.
    private final class Loan {
        let task: BGTask
        private(set) var open = true
        private var says: Stay.Reason?

        init(_ task: BGTask, says: Stay.Reason?) { (self.task, self.says) = (task, says) }

        func giveBack(_ success: Bool) {
            guard open else { return }
            open = false
            task.setTaskCompleted(success: success)
        }

        /// What the user still has to be told; only the first one who asks gets it.
        func word() -> Stay.Reason? {
            defer { says = nil }
            return says
        }
    }

    // ----- 1: a continued task

    private func ask() {
        guard #available(iOS 26, *) else { return }
        let id = "\(Self.nightID).\(UUID().uuidString)"
        let ok = BGTaskScheduler.shared.register(forTaskWithIdentifier: id, using: .main) { [weak self] task in
            MainActor.assumeIsolated { self?.continued(task, id) }
        }
        guard ok else { return refused("the identifier isn't permitted", never: true) }
        request = id
        since = now
        let asked = now, (title, subtitle) = summary(mine, work(mine))
        Self.log("asked for a continued task")
        Task {
            let error = await Self.submit {
                let r = BGContinuedProcessingTaskRequest(identifier: id, title: title, subtitle: subtitle)
                // Under load the system would refuse at once, and there may be no moment for another
                // try. In its queue the request also survives the leaving.
                r.strategy = .queue
                return r
            }
            guard request == id else { return }
            if let error {
                request = nil
                let e = error as NSError
                // Off in the system, or not in this signature: another try says the same.
                let never = e.domain == "BGTaskSchedulerErrorDomain" && [1, 3].contains(e.code)
                return refused("\(e.domain) \(e.code)", never: never)
            }
            try? await Task.sleep(for: .seconds(5))
            if request == id, task == nil { Self.log("not given yet after \(Int(now - asked)) s, it waits in the system's queue") }
        }
    }

    /// Off the main thread, as the system wants it. From iOS 27 on only the new call tells everything
    /// that went wrong; the old one says yes and nothing comes.
    @concurrent
    nonisolated private static func submit(_ make: @Sendable () -> BGTaskRequest) async -> (any Error)? {
        let request = make()
        do {
            #if !ISIM
            if #available(iOS 27, *) {
                try await BGTaskScheduler.shared.submitTaskRequest(request)
                return nil
            }
            #endif
            try BGTaskScheduler.shared.submit(request)
            return nil
        } catch {
            return error
        }
    }

    private func refused(_ why: String, never: Bool) {
        stay.refused(never: never, at: now)
        let device = UIApplication.shared.backgroundRefreshStatus == .available ? "" : ", background refresh is off"
        Self.log("no continued task: \(why)\(device)\(never ? "; not asked again until the next opening" : "")")
    }

    private func withdraw() {
        guard let id = request else { return }
        request = nil
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: id)
        Self.log("the request is withdrawn after \(Int(now - since)) s")
    }

    private func continued(_ new: BGTask, _ id: String) {
        // Withdrawn while the system was starting it.
        guard id == request, task == nil else { return new.setTaskCompleted(success: true) }
        request = nil
        task = new
        // What the system doesn't have yet goes on here, which is faster.
        gate?.withLock { $0 = false }
        let acts = stay.given(work(mine), at: now)
        Self.log("the task is given after \(((now - since) * 10).rounded() / 10) s, \(away ? "after leaving" : "on the screen")\(acts.isEmpty ? "" : ", when the system has all the files")")
        since = now
        course = Course()
        titled = (0, "")
        // Without this handler the system ends the task without a word.
        new.expirationHandler = { [weak self] in OnMain.run { self?.expired(id) } }
        // Prism's own Live Activity stays then: it is what says that the system downloads.
        guard acts.isEmpty else { return perform(acts) }
        systemShows(true)
        if away, !stay.plays { wakeUp() }
        look()
    }

    /// The task has come from the queue, perhaps after Prism slept, or a call is over: what was said isn't true
    /// any more, and the connections from before the sleep are dead.
    private func wakeUp() {
        untell()
        stopped = nil
        KeepOffer.shared.due(false)
        Task { await revive() }
    }

    /// Prism slept, and isn't on the screen: the core looks for what froze and goes quiet again.
    private func revive() async {
        await store.core?.enteredForeground()
        await hide()
    }

    /// The user pressed Stop on it, or the system needs the phone for something else.
    private func expired(_ id: String) {
        if let old = returning, old.task.identifier == id {
            Self.log("the system ended the task while it was given back")
            gate?.withLock { $0 = false }
            let time = Grace()
            Task {
                if let why = old.word() { await say(why) }
                old.giveBack(false)
                time.end()
            }
            return
        }
        guard let old = task, old.identifier == id else { return }
        let time = Grace()
        Self.log("the system ended the task after \(length) at \(percent), \(stay.waited > 0 ? "\(Int(stay.waited)) s without news" : "while it was moving"), \(away ? "in the background" : "on the screen")")
        let acts = stay.ended(at: now)
        // Nothing has stopped while Prism plays, and the system's entry must not say so.
        if away, !stay.plays { lastTitle(old, .system) }
        task = nil
        systemShows(false)
        guard !acts.isEmpty else {
            if stay.plays { Self.log("the silence keeps Prism awake, it goes on") }
            old.setTaskCompleted(success: false)
            return time.end()
        }
        Task {
            // The system ends the whole app when the task isn't given back in a moment.
            await carry(acts, nil, hurry: true)
            // Without any time of its own Prism sleeps right after that line.
            if !time.valid { await lastWord() }
            old.setTaskCompleted(success: false)
            if time.valid { await shortTime() }
            time.end()
        }
    }

    private var length: String { "\(Int(now - since)) s" }
    private var percent: String { "\(Int(course.part * 100)) %" }

    /// "iPhone paused the download", also in the notification.
    static var paused: String { t("{device} paused the download", ["device": Phone.kind]) }

    private func report(_ mine: [Item], _ w: Work, to task: BGTask) {
        guard #available(iOS 26, *), let continued = task as? BGContinuedProcessingTask else { return }
        let pieces = mine.map { i in
            let p = store.live(i.id).progress
            return Course.Piece(id: i.id, done: p?.downloaded ?? i.downloaded, size: p?.size ?? i.size, fraction: p?.fraction, joins: i.status == .processing)
        }
        course.step(pieces, at: now) { store.item($0)?.status == .completed }
        continued.progress.totalUnitCount = Course.whole
        continued.progress.completedUnitCount = course.units
        let (name, detail) = summary(mine, w)
        // A new speed can wait a moment, a new state can't.
        if titled.text != name || now - titled.at >= 3 { title(task, name, detail) }
    }

    private func complete(_ task: BGTask?) {
        guard #available(iOS 26, *), let task = task as? BGContinuedProcessingTask else { return }
        task.progress.totalUnitCount = Course.whole
        task.progress.completedUnitCount = Course.whole
    }

    private func title(_ task: BGTask, _ name: String, _ detail: String) {
        guard #available(iOS 26, *), let task = task as? BGContinuedProcessingTask else { return }
        titled = (now, name)
        if task.title != name || task.subtitle != detail { task.updateTitle(name, subtitle: detail) }
    }

    private func summary(_ mine: [Item], _ w: Work) -> (String, String) {
        // Those that run; when none does, those that wait.
        let running = mine.filter(\.isRunning), of = running.isEmpty ? mine : running
        let what = what(of)
        if w.busy == 0, w.waits > 0 {
            return (w.offline > 0 ? t("Waiting for a connection") : w.wifi > 0 ? t("Waiting for Wi-Fi") : t("Waiting because of the battery"), what)
        }
        guard w.busy > 0 else { return (t("Prism is working"), "") }
        let speed = store.activity.speed
        return (t("Prism is downloading"), Format.line(what, speed > 0 ? Format.speed(speed) : of.count == 1 ? of[0].look(store.live(of[0].id).progress).title : nil))
    }

    private func what(_ of: [Item]) -> String {
        let hide = store.settings?.mobile.notify.hideNames ?? false
        return of.count == 1 && !hide ? of[0].title : of.isEmpty ? "" : t("{count} downloads", ["count": of.count])
    }

    // ----- 2: leaving and coming back

    /// The app is about to leave the screen. Tasks for the system made now count as made on the
    /// screen; made later, the system would put them off until the phone is on a charger.
    func leaving() {
        leftAt = now
        late = 0
        guard mode != .appOnly else { return }
        let mine = mine, w = work(mine)
        let offered = Set(store.core?.handoffCandidates() ?? []).intersection(forSystem)
        // Without a size the core won't let go of it. What waits for Wi-Fi isn't counted: nobody asks for that.
        let plain = mine.count { offered.contains($0.id) && [nil, .offline].contains($0.hold) && !only($0) && (store.live($0.id).progress?.size ?? $0.size) != nil }
        // What is done in a moment is done in the time every app gets.
        let soon = store.activity.etaSecs.map { $0 < 20 } ?? false && w.busy == Int(store.activity.downloading) && w.waits == 0 && !w.works
        let had = stay.given ? "has a task" : stay.asked ? "has asked" : "has no task"
        Self.log("leaving the screen, \(had): \(w.busy) run (\(plain) plain), \(w.waits) wait\(w.works ? ", something works" : ""), low power \(ProcessInfo.processInfo.isLowPowerModeEnabled ? "on" : "off")")
        // Before the files are given away: with it they stay here.
        stay.leaves(w, at: now, sound: maySound)
        play(w)
        let stays = stay.plays && mode == .auto
        perform(stay.leaving(w, plain: plain, offers: !offered.isEmpty && !stays, soon: soon, at: now, may: may(mine, w)))
    }

    func left() {
        slept = false
        let w = work(mine)
        // Control Centre can have been open for long, and something new has begun under it.
        if maySound, !stay.plays { stay.leaves(w, at: now, sound: true) }
        stay.left(at: now)
        SystemDownloads.shared.behind(true)
        play(w)
        // With a task or the silence Prism runs anyway.
        let time = held ? nil : Grace()
        Task {
            // Shared into Prism and gone at once: the core may be just starting.
            for _ in 0..<40 where store.core == nil && away { try? await Task.sleep(for: .milliseconds(250)) }
            if !held { await hide() }
            // What the system doesn't take stays here, and that is known only at the end.
            for _ in 0..<80 where gate != nil && away && !held { try? await Task.sleep(for: .milliseconds(250)) }
            if !held, stay.worth(work(mine), at: now) { await shortTime() } else { await asleep(nil) }
            time?.end()
        }
    }

    // ----- silence

    private var maySound: Bool {
        #if PRISM_STORE
        false
        #else
        mode != .appOnly && store.settings?.mobile.background.keepAwake ?? false
        #endif
    }

    /// Begins to play when it is time for it: in the moment of leaving, and once more when that didn't work
    /// or something took the sound away.
    private func play(_ w: Work) {
        #if !PRISM_STORE
        if stay.plays { Silence.shared.look() }
        guard stay.wantsSound(w, at: now) else { return }
        if let why = Silence.shared.start() {
            stay.silenced(at: now)
            return Self.log("no silence: \(why)")
        }
        let told = stay.told
        stay.played(at: now)
        Self.log("silence plays\(stay.away ? ", \(Int(now - leftAt)) s after leaving" : ""), Prism stays awake")
        // What the system doesn't have yet goes on here.
        if mode == .auto { gate?.withLock { $0 = false } }
        guard stay.away, told || slept || late > 0 else { return }
        slept = false
        wakeUp()
        // The system takes its time with those it got after the leaving.
        guard late > 0 else { return }
        late = 0
        stay.expect(at: now)
        Task { await SystemDownloads.shared.catchUp() }
        #endif
    }

    private func hush() {
        #if !PRISM_STORE
        if Silence.shared.plays { Self.log("the silence ends") }
        Silence.shared.stop()
        #endif
    }

    /// A call, an alarm: the system takes the sound, and without a task Prism has only its short time.
    private func silenced(_ why: String) {
        guard stay.plays else { return }
        stay.silenced(at: now)
        Self.log("the silence is over: \(why), \(task == nil ? "without a task" : "the task still runs")")
        guard away, task == nil else { return }
        let time = Grace()
        Task {
            if time.valid { await shortTime() } else { await lastWord() }
            time.end()
        }
    }

    /// The call is over. The system can have woken Prism only to say so.
    private func quietAgain() {
        stay.quietAgain(at: now)
        guard away, stay.wantsSound(work(mine), at: now) else { return }
        let time = Grace()
        look()
        Task {
            if !held { await shortTime() }
            time.end()
        }
    }

    /// The core saves everything and goes quiet. The user can be back before it has.
    private func hide() async {
        guard away else { return }
        await store.core?.enteredBackground()
        if !away { await store.core?.enteredForeground() }
    }

    /// Something short that has to end before the system puts the app to sleep.
    func last(_ work: Task<Void, Never>?) {
        guard let work, task == nil else { return }
        let time = Grace()
        Task {
            await work.value
            time.end()
        }
    }

    /// The time every app gets: about half a minute. The core goes on until it is nearly over.
    private func shortTime() async {
        let begun = now
        var over = false
        while away, !held {
            look()
            guard stay.worth(work(mine), at: now) else { break }
            // Playing music has no end to it.
            let rest = UIApplication.shared.backgroundTimeRemaining
            over = rest <= 8
            if over { break }
            try? await Task.sleep(for: .seconds(rest > 60 ? 5 : 1))
        }
        guard away, !held else { return }
        Self.log("\(over ? "the short time is over" : "nothing is left to do in the short time") after \(Int(now - begun)) s")
        await lastWord()
    }

    /// Prism is about to be put to sleep, whatever it does.
    private func lastWord() async {
        var w = work(mine)
        if w.any || w.waits > 0 || late > 0 { await carry(stay.timeOver(w, at: now), nil, hurry: true) }
        // The user can be back since then, or a task has come from the queue.
        guard away, !held else { return }
        w = work(mine)
        await asleep(w.any || w.waits > 0 && stay.owed ? stay.reason(w, now) ?? .system : nil)
    }

    private func asleep(_ why: Stay.Reason?) async {
        slept = !held
        perform(stay.unneeded(work(mine), at: now))
        await hide()
        // Also with a task: when the system ends the whole app, this is what starts it again. Otherwise it
        // comes for nothing, and `awake` sends it back.
        schedule()
        await sleeping()
        if mine.isEmpty {
            // All that had stopped is here after all.
            stopped = nil
            if why == nil, late == 0 { untell() }
        } else if let why, stay.owed, stay.away {
            stopped = why
        }
        // What the system got after the leaving may wait for a charger, and that looks the same as a stop.
        if stopped == .system || late > 0 {
            KeepOffer.shared.due(true)
        } else if mine.isEmpty, inSystem.isEmpty {
            KeepOffer.shared.due(false)
        }
    }

    private var away: Bool { UIApplication.shared.applicationState == .background }

    func back() async {
        let w = work(mine)
        if stay.away {
            Self.log("back on the screen after \(Int(now - leftAt)) s: \(stay.given ? "the task still runs" : "without a task")\(stay.plays ? ", silence plays" : ""), \(w.busy) run, \(w.waits) wait, the system has \(store.items.count { $0.hold == .system })")
        }
        let stood = stopped
        // On a fresh start the list isn't here yet, and this comes again.
        if store.core != nil { KeepOffer.shared.back(left: !mine.isEmpty || !inSystem.isEmpty) }
        stopped = nil
        slept = false
        stay.came(at: now)
        hush()
        SystemDownloads.shared.behind(false)
        // Side by side: what the system has downloaded can take a while to copy, and the dead
        // connections of the other downloads don't have to wait for that.
        let core = store.core
        async let front: Void? = core?.enteredForeground()
        if mode == .system {
            await SystemDownloads.shared.catchUp()
        } else {
            await SystemDownloads.shared.takeBack()
        }
        _ = await front
        guard !stay.away else { return }
        look()
        if let stood, mode != .appOnly, work(mine).any { self.stood(stood) }
    }

    /// "Through the system" in Settings: plain files go there as soon as they run.
    func giveAway() async {
        guard mode == .system, !giving else { return }
        giving = true
        await SystemDownloads.shared.handOver(only: forSystem, quiet: true)
        // This is called with every change of the speed, and what only Prism can download is asked
        // about again each time.
        try? await Task.sleep(for: .seconds(3))
        giving = false
    }

    /// The system let Prism run for what it has downloaded, and puts it to sleep as soon as it says
    /// it is done. Before that the core needs a moment to put the files in their places and to
    /// download what is missing.
    func woken() async {
        let time = Grace()
        defer { time.end() }
        for _ in 0..<40 where store.core == nil { try? await Task.sleep(for: .milliseconds(250)) }
        // What it begins shows up a moment later.
        try? await Task.sleep(for: .seconds(1))
        guard away, !held else { return }
        stay.left(at: now)
        SystemDownloads.shared.behind(true)
        late = 0
        Self.log("woken: the system is done with something, \(work(mine).busy) run")
        await revive()
        await shortTime()
    }

    /// Not those that wait to save the battery: the system wouldn't.
    private var forSystem: Set<String> { Set(mine.filter { $0.hold != .power }.map(\.id)) }

    /// `hurry`: after a few seconds the rest stays here. The core waits long for a download that doesn't stop,
    /// and the system doesn't wait at all.
    private func handOver(hurry: Bool) async {
        // With a task or the silence Prism goes on by itself.
        guard mode != .appOnly, gate == nil, !stay.given, !stay.plays || mode == .system else { return }
        let gate = Locked(true), only = forSystem
        self.gate = gate
        let work = Task {
            let taken = await SystemDownloads.shared.handOver(only: only) { gate.withLock { $0 } }
            self.gate = nil
            late += taken.late
        }
        if hurry {
            let done = await Once.answer(within: 4, or: false) { done in
                Task {
                    await work.value
                    done(true)
                }
            }
            if !done {
                gate.withLock { $0 = false }
                Self.log("the hand-over takes too long, the rest stays here")
            }
            return
        }
        await work.value
        perform(stay.unneeded(self.work(mine), at: now))
        // Something the system didn't take after all, and in this moment it can still be asked for time.
        guard UIApplication.shared.applicationState == .inactive else { return }
        let w = self.work(mine)
        if w.any || w.offline > 0 { perform(stay.leaving(w, plain: 0, offers: false, soon: false, at: now, may: may(mine, w, left: true))) }
    }

    /// The time an app gets after it left the screen. Asked for at once, not in a task: the system
    /// may put the app to sleep before the task's turn comes.
    private final class Grace {
        private var id = UIBackgroundTaskIdentifier.invalid

        init() {
            id = UIApplication.shared.beginBackgroundTask(withName: "prism.leaving") { [weak self] in
                MainActor.assumeIsolated { self?.end() }
            }
        }

        /// The system has given some.
        var valid: Bool { id != .invalid }

        func end() {
            guard id != .invalid else { return }
            UIApplication.shared.endBackgroundTask(id)
            id = .invalid
        }
    }

    // ----- 3: woken by the system

    private func schedule() {
        guard Self.permitted, mode != .appOnly else { return }
        let w = work(mine)
        guard w.any || w.waits + w.later > 0 || store.queues.contains(where: { $0.schedule.enabled }) else { return }
        let refresh = Self.refreshID, night = Self.nightID, power = store.settings?.mobile.battery.chargingOnly ?? false
        let downloads = w.busy + w.waits + w.later > 0
        Task {
            let first = await Self.submit {
                let r = BGAppRefreshTaskRequest(identifier: refresh)
                r.earliestBeginDate = Date(timeIntervalSinceNow: 15 * 60)
                return r
            }
            let second = !downloads ? nil : await Self.submit {
                let r = BGProcessingTaskRequest(identifier: night)
                r.requiresNetworkConnectivity = true
                r.requiresExternalPower = power
                return r
            }
            for e in [first, second].compactMap({ $0 as NSError? }) { Self.log("the system won't wake Prism later: \(e.domain) \(e.code)") }
        }
    }

    private func awake(_ task: BGTask) {
        guard stay.wakes(onScreen: !away) else {
            Self.log("woken for a while, and Prism runs already")
            return task.setTaskCompleted(success: true)
        }
        let begun = now
        stay.left(at: now)
        SystemDownloads.shared.behind(true)
        late = 0
        let work = Task {
            for _ in 0..<40 where store.core == nil { try? await Task.sleep(for: .milliseconds(250)) }
            // Asked for before the setting was changed; only now it can be read.
            guard mode != .appOnly else {
                Self.log("woken for a while, and Prism works only while it is open")
                await asleep(nil)
                return task.setTaskCompleted(success: true)
            }
            Self.log("woken for a while (\(task is BGProcessingTask ? "processing" : "refresh")): \(self.work(mine).busy) run, \(self.work(mine).waits) wait")
            await store.core?.enteredForeground()
            // Waiting things need a moment to start.
            try? await Task.sleep(for: .seconds(3))
            // A continued task can still come from the queue; then this while isn't needed any more.
            while self.work(mine).any, !held, !Task.isCancelled {
                look()
                try? await Task.sleep(for: .seconds(1))
            }
            let cut = Task.isCancelled
            // In a task of its own: in a cancelled one every wait is over at once.
            await Task {
                look()
                // Nor is it going to sleep when the user has opened it meanwhile.
                guard away, !held else { return }
                await carry(stay.wakeOver(cut: cut), nil, hurry: true)
                guard away, !held else { return }
                Self.log("asleep again after \(Int(now - begun)) s, \(cut ? "the system ended it" : "all is done")")
                await asleep(cut ? .system : nil)
            }.value
            task.setTaskCompleted(success: !cut)
        }
        task.expirationHandler = { work.cancel() }
    }
}
