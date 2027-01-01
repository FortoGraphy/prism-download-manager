import Foundation
import PrismCore
import PrismShared

/// Downloads the system goes on with while Prism sleeps.
///
/// When the app is about to leave the screen and may not go on, the core stops a plain file
/// download and says what is left of it as a few big ranges. They become tasks of one background
/// `URLSession`; the system runs them in its own process, wakes Prism when they are done, and the
/// core puts the pieces into the file. What the system gives up on, the core downloads itself.
///
/// Its process is another one, and after Prism slept it is not to be relied on: it may say nothing
/// more of the progress, not answer what it still has, nor let go of a task. So nothing here waits
/// for it for long, and while Prism is on the screen `watch` looks every second whether something
/// stands still there: a download is never left to it for good.
nonisolated final class SystemDownloads: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    static let shared = SystemDownloads()

    /// Which piece a task is; it travels with the task, also over a restart of the app.
    private struct Piece: Codable {
        var id: String
        var start: UInt64
        var end: UInt64
        var total: UInt64
        /// The file's version, as sent in `If-Range`: an ETag or a date.
        var version: String?
        /// Made while Prism wasn't on the screen.
        var late: Bool?
    }

    private struct State {
        var session: URLSession?
        var core: Core?
        /// Pieces between "the file is here" and "the core has it".
        var applying = 0
        /// The same by the name of the file: nobody gives one to the core twice.
        var taking: Set<String> = []
        /// How often the core couldn't take a piece in this run.
        var failed: [String: Int] = [:]
        /// Tasks we were told the end of, or that we have given up; `allTasks` can still have them.
        var over: Set<Int> = []
        /// The tasks of this run, for when the system doesn't say what it has.
        var made: [Int: URLSessionTask] = [:]
        /// It didn't answer the last time.
        var deaf = false
        /// The session is being ended, since then; the next one has the same name.
        var closing: TimeInterval?
        /// How much each had brought at the last look, and since when nothing more has come.
        var seen: [String: (got: UInt64, since: TimeInterval)] = [:]
        /// Whether what a stopped task has brought can be found on the disk; nil until one was stopped.
        var findable: Bool?
        /// `watch` runs.
        var watching = false
        /// The system stood still with these while Prism was on the screen: how often, and until when they stay here.
        var stood: [String: (times: Int, until: TimeInterval)] = [:]
        /// Pieces the disk has no room for, and when that was tried.
        var full: [String: TimeInterval] = [:]
        /// Downloads whose tasks this run has made or is just making. The core gives the same
        /// ranges again when it is asked twice, and they would be downloaded twice.
        var given: Set<String> = []
        /// The core has let go of these, or is about to, and the system doesn't have all their tasks
        /// yet. Nobody may take that for a download the system is done with.
        var making: Set<String> = []
        /// Being taken from the system right now; what happens next is decided there.
        var stopping: Set<String> = []
        /// The user is just doing something with these; the system gets none of them meanwhile.
        /// How many times each, as two such things can overlap.
        var kept: [String: Int] = [:]
        /// Prism is on the screen: what is left of a download is better off in the core.
        var front = false
        /// The system's word that we are done with the events it woke us for.
        var done: [@Sendable () -> Void] = []
        /// It has told us all of them.
        var toldAll = false
        /// Progress of the running tasks: item → task → bytes. A finished one isn't here any
        /// more; the core counts it.
        var got: [String: [Int: Int64]] = [:]
        /// When the screen heard about each the last time; the system says it with every packet.
        var told: [String: TimeInterval] = [:]
        var progress: (@Sendable (String, UInt64) -> Void)?
        var trouble: (@Sendable (any Error) -> Void)?
        /// The system failed at these since the start; they aren't given to it again.
        var refused: Set<String> = []
        /// How often in a row the core kept one for itself. It can be only for now: its size isn't known yet.
        var declined: [String: Int] = [:]
        /// Prism isn't on the screen, and what the system gets now it does when it likes.
        var behind = false
    }

    private let state = Locked(State())
    /// Questions for the system that it may never answer; tests answer them their own way.
    private let list: @Sendable (URLSession, @escaping @Sendable ([URLSessionTask]) -> Void) -> Void
    private let cancel: @Sendable (URLSessionDownloadTask, @escaping @Sendable (Data?) -> Void) -> Void

    init(
        list: @escaping @Sendable (URLSession, @escaping @Sendable ([URLSessionTask]) -> Void) -> Void = { $0.getAllTasks(completionHandler: $1) },
        cancel: @escaping @Sendable (URLSessionDownloadTask, @escaping @Sendable (Data?) -> Void) -> Void = { $0.cancel(byProducingResumeData: $1) }
    ) {
        self.list = list
        self.cancel = cancel
    }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
    /// With less than this a try whether it can be found again isn't worth it.
    private static let much: UInt64 = 32 << 20
    static var sessionID: String { AppFiles.bundleID + ".downloads" }
    /// iOS slows apps with hundreds of tasks down.
    private static let limit = 24

    private var session: URLSession {
        state.withLock { s in
            if let session = s.session { return session }
            let c = URLSessionConfiguration.background(withIdentifier: Self.sessionID)
            c.sessionSendsLaunchEvents = true
            c.isDiscretionary = false
            c.httpMaximumConnectionsPerHost = 4
            c.timeoutIntervalForResource = 3 * 24 * 3600
            c.httpShouldSetCookies = false
            c.httpCookieAcceptPolicy = .never
            let session = URLSession(configuration: c, delegate: self, delegateQueue: nil)
            s.session = session
            return session
        }
    }

    /// The core runs: takes in pieces that came before it did, and closes hand-overs whose
    /// tasks are gone. `progress`: item and how much of it the system has that the core doesn't.
    /// `trouble`: something only the user can help with, like a full disk.
    func connect(
        _ core: Core, progress: @escaping @Sendable (String, UInt64) -> Void, trouble: @escaping @Sendable (any Error) -> Void
    ) async {
        state.withLock {
            $0.core = core
            $0.progress = progress
            $0.trouble = trouble
        }
        await applyWaiting()
        // The session may exist only since now. What ended while Prism didn't run is still on its
        // way to us, and until it is here it looks as if nothing was left.
        _ = session
        if !core.handoffs().isEmpty { try? await Task.sleep(for: .seconds(2)) }
        await review()
    }

    /// The system started the app for its events; `done` when they are all handled.
    func woken(done: @escaping @Sendable () -> Void) {
        state.withLock { $0.done.append(done) }
        _ = session
        settle()
    }

    /// It hasn't failed at this one, and the core lets go of it: a server that can't continue, a proxy or
    /// a sign-in of its own is only for Prism.
    func takes(_ id: String) -> Bool { state.withLock { !$0.refused.contains(id) && $0.declined[id, default: 0] < 2 } }

    /// Prism has left the screen, or is back on it.
    func behind(_ on: Bool) {
        state.withLock {
            $0.behind = on
            // What came while Prism slept says nothing about how it goes now.
            $0.seen = [:]
        }
    }

    /// How many downloads the system took, and how many of them when Prism wasn't on the screen any more:
    /// with those it takes its time.
    struct Taken: Equatable, Sendable {
        var all = 0
        var late = 0
    }

    /// Gives the system what it can finish without us.
    /// `only`: the core also offers what waits for the charger, and the system knows nothing of that.
    /// `quiet`: asked all the time, so only news is worth a line in the log.
    /// `going`: false as soon as the rest is better off in the core.
    @discardableResult
    func handOver(only: Set<String>? = nil, quiet: Bool = false, going: @Sendable () -> Bool = { true }) async -> Taken {
        guard let core = state.withLock({ s in
            s.front = false
            return s.core
        }), open() else { return Taken() }
        var room = Self.limit - (await allTasks()).count
        var taken = Taken()
        let had = Set(core.handoffs().map(\.id))
        let offered = core.handoffCandidates().filter { !had.contains($0) && only?.contains($0) ?? true }
        var asked: [String] = []
        for id in offered where asked.count < room && going() {
            let free = state.withLock { s in
                guard !s.front, !s.refused.contains(id), !s.stopping.contains(id), s.kept[id] == nil, !quiet || s.stood[id]?.until ?? 0 <= Self.now,
                      s.given.insert(id).inserted
                else { return false }
                s.making.insert(id)
                return true
            }
            if free { asked.append(id) }
        }
        // All of them at once: the core stops them in the same moment. One after another the last ones
        // would come when Prism isn't on the screen any more.
        await withTaskGroup(of: (String, Result<Handoff?, any Error>).self) { group in
            for id in asked {
                group.addTask {
                    do { return (id, .success(try await core.handoff(id: id))) } catch { return (id, .failure(error)) }
                }
            }
            var left = asked.count
            for await (id, answer) in group {
                defer {
                    state.withLock { _ = $0.making.remove(id) }
                    left -= 1
                }
                switch answer {
                case .failure(let error):
                    state.withLock { _ = $0.given.remove(id) }
                    appLog(level: "warn", message: "not handed over: \(error)")
                case .success(nil):
                    state.withLock {
                        $0.given.remove(id)
                        $0.declined[id, default: 0] += 1
                    }
                case .success(let h?):
                    state.withLock { $0.declined[id] = nil }
                    // The user is back already, or a task has come: the core goes on with it.
                    guard going(), !state.withLock({ $0.front }) else {
                        await finish(id)
                        continue
                    }
                    let late = state.withLock { $0.behind }
                    let tasks = (h.ifRange == nil ? h.ranges : Self.divide(h.ranges, most: min(8, room / left))).compactMap { task(h, $0, late) }
                    guard !tasks.isEmpty else {
                        state.withLock { _ = $0.refused.insert(id) }
                        await finish(id)
                        continue
                    }
                    if late { taken.late += 1 }
                    tasks.forEach { $0.resume() }
                    room -= tasks.count
                    taken.all += 1
                }
            }
        }
        if taken.all > 0 || !quiet && !offered.isEmpty { appLog(level: "info", message: "background: the system took \(taken.all) of \(offered.count) plain downloads, \(taken.late) of them after leaving") }
        if state.withLock({ $0.front }) { await takeBack() } else { watch() }
        return taken
    }

    /// The core gives a few ranges, and one can be most of the file: in the end a single
    /// connection would decide how long all of it takes. The biggest are halved until there are
    /// `most`; the system runs four at once. Only for a file whose version the server names: a
    /// part from the middle has nothing on the disk to be compared with.
    static func divide(_ ranges: [HandoffRange], most: Int) -> [HandoffRange] {
        var out = ranges
        while out.count < most, let i = out.indices.max(by: { out[$0].end - out[$0].start < out[$1].end - out[$1].start }) {
            let r = out[i]
            guard r.end > r.start, r.end - r.start >= 16 << 20 else { break }
            let middle = r.start + (r.end - r.start) / 2
            out[i].end = middle
            var rest = r
            rest.start = middle + 1
            out.insert(rest, at: i + 1)
        }
        return out
    }

    /// Back in the app when the system should keep what it has: what it finished is taken, and what it
    /// takes its time with.
    func catchUp() async {
        state.withLock { $0.front = false }
        await look()
        watch()
    }

    /// Given to the system while Prism wasn't on the screen. It may put them off until the phone is on a
    /// charger, and opening Prism changes nothing about that; so Prism goes on with them by itself.
    private func late(_ own: [URLSessionTask]) -> Bool { own.contains { piece($0)?.late == true } }

    /// Settings allow less than when these were given: Prism has them again, and the core decides anew.
    func letGo(_ which: @Sendable (Handoff) -> Bool) async {
        guard let core = state.withLock({ $0.core }) else { return }
        // Of those that are just on their way nobody knows yet under what terms.
        let ids = Set(core.handoffs().filter(which).map(\.id)).union(state.withLock { $0.making })
        for id in ids.sorted() { await stop(id) }
    }

    /// Back in the app: Prism goes on with everything itself. That is faster, and what the user sees is
    /// true. What the system has brought so far is kept.
    func takeBack() async {
        state.withLock { $0.front = true }
        await look()
        watch()
    }

    /// While Prism is on the screen and the system has something, somebody looks after it.
    private func watch() {
        guard state.withLock({ s in
            guard !s.watching, !s.behind, s.core != nil else { return false }
            s.watching = true
            return true
        }) else { return }
        Task {
            while true {
                try? await Task.sleep(for: .seconds(1))
                guard let core = state.withLock({ $0.behind ? nil : $0.core }), !core.handoffs().isEmpty || state.withLock({ !$0.making.isEmpty }) else { break }
                await look(patient: true)
            }
            state.withLock { $0.watching = false }
            // Something can have come in between.
            if state.withLock({ !$0.behind && !$0.making.isEmpty }) { watch() }
        }
    }

    /// Looks at each download of the system's and takes back what shouldn't be there. `patient`: a piece
    /// the disk had no room for is tried again only now and then.
    private func look(patient: Bool = false) async {
        guard let core = state.withLock({ $0.core }) else { return }
        await applyWaiting(patient: patient)
        let tasks = await tasksByItem()
        let pieces = Dictionary(grouping: waiting(), by: \.0.id)
        let open = core.handoffs()
        // Nobody wants the bytes of these any more.
        for (id, own) in tasks where !open.contains(where: { $0.id == id }) { own.forEach { $0.cancel() } }
        var back: [String] = []
        for h in open where !state.withLock({ $0.making.contains(h.id) || $0.stopping.contains(h.id) }) {
            let own = tasks[h.id] ?? [], runs = own.filter { $0.state != .completed }
            let got = runs.reduce(0) { $0 + UInt64(clamping: $1.countOfBytesReceived) }
            let (still, how) = state.withLock { s -> (TimeInterval, Standing) in
                let now = Self.now
                if s.seen[h.id].map({ $0.got != got }) ?? true { s.seen[h.id] = (got, now) }
                let files = pieces[h.id] ?? []
                return (now - (s.seen[h.id]?.since ?? now), Standing(
                    front: s.front, late: late(own), waits: files.contains { s.full[$0.1.lastPathComponent] != nil },
                    // Whose tasks this run hasn't made it knows only from the system.
                    unknown: own.isEmpty && s.deaf && !s.given.contains(h.id), arrives: !files.isEmpty || own.count > runs.count,
                    runs: !runs.isEmpty, got: got, all: own.compactMap(piece).reduce(0) { $0 + $1.end - $1.start + 1 }, findable: s.findable
                ))
            }
            // Some versions of iOS say nothing of the progress after the app slept until a task is told to run.
            if still == 0 || still >= 3 { runs.forEach { $0.resume() } }
            if how.back(still) {
                if !how.front, how.runs, !how.late {
                    // It can be only the connection. The second time it is the system.
                    state.withLock { s in
                        let times = (s.stood[h.id]?.times ?? 0) + 1
                        s.stood[h.id] = (times, Self.now + 60)
                        if times > 1 { s.refused.insert(h.id) }
                    }
                }
                if still >= 4 { appLog(level: "info", message: "background: the system stood still with a download for \(Int(still)) s, Prism goes on with it") }
                back.append(h.id)
            } else if got > 0 {
                state.withLock { $0.progress }?(h.id, got)
            }
        }
        await withTaskGroup(of: Void.self) { group in
            for id in back { group.addTask { await self.stop(id, trying: true) } }
        }
        await renew(core)
    }

    /// How it stands with one the system has.
    struct Standing {
        /// Prism is on the screen and wants everything.
        var front = true
        var late = false
        /// A piece of it waits for room on the disk.
        var waits = false
        /// The system doesn't say whether it has it.
        var unknown = false
        /// A part of it is here or just coming in.
        var arrives = false
        var runs = true
        var got: UInt64 = 0
        var all: UInt64 = 0
        var findable: Bool?

        /// Whether Prism takes it back; `still`: seconds since something has come.
        func back(_ still: TimeInterval) -> Bool {
            if waits { return false }
            // Ending it now would throw that away; it takes a moment, not longer.
            if arrives || unknown { return still >= 4 }
            if !runs || late { return true }
            guard front else { return still >= 15 }
            return SystemDownloads.hardlyStarted(got: got, of: all) || findable != false || still >= 8
        }
    }

    /// A session that doesn't answer won't do for the next leaving either. Nothing of the user's is in it any more.
    private func renew(_ core: Core) async {
        guard core.handoffs().isEmpty else { return }
        let old = state.withLock { s -> URLSession? in
            guard s.deaf, s.making.isEmpty, let session = s.session else { return nil }
            (s.session, s.closing, s.deaf) = (nil, Self.now, false)
            (s.over, s.made, s.got) = ([], [:], [:])
            return session
        }
        guard let old else { return }
        appLog(level: "warn", message: "background: the system doesn't answer about its downloads, a new session")
        old.invalidateAndCancel()
    }

    /// The one before is gone, so there can be a session.
    private func open() -> Bool { state.withLock { $0.closing.map { Self.now - $0 > 10 } ?? true } }

    func urlSession(_: URLSession, didBecomeInvalidWithError _: (any Error)?) { state.withLock { $0.closing = nil } }

    /// What a running task has is lost when it is stopped: at most a little of the data the user
    /// may pay for, and never most of a piece that is nearly here.
    static func hardlyStarted(got: UInt64, of all: UInt64) -> Bool { got < 8 << 20 && got <= all / 8 }

    /// From now until `free` the system gets none of these.
    func keep(_ ids: [String]) { state.withLock { s in ids.forEach { s.kept[$0, default: 0] += 1 } } }

    func free(_ ids: [String]) {
        state.withLock { s in
            for id in ids { s.kept[id] = s.kept[id].flatMap { $0 > 1 ? $0 - 1 : nil } }
        }
    }

    /// The system has this one or is just getting it. The list on the screen says so a moment later.
    func has(_ id: String) -> Bool { state.withLock { $0.given.contains(id) } }

    /// The system must let go of one; when this returns, Prism has it again, also when the system didn't
    /// answer. `drop`: what the system has is of no use any more, and it stands still then. `trying`: not
    /// at the price of a lot that was downloaded already and can't be found.
    func stop(_ id: String, drop: Bool = false, trying: Bool = false) async {
        // Somebody else may be just giving it to the system or taking it back. A pause or a delete
        // that didn't wait for that would come to a download the core doesn't have, and be lost.
        var ours = false
        for _ in 0..<(trying ? 1 : 600) {
            ours = state.withLock { s in !s.making.contains(id) && s.stopping.insert(id).inserted }
            if ours { break }
            try? await Task.sleep(for: .milliseconds(50))
        }
        guard ours else { return }
        defer { state.withLock { _ = $0.stopping.remove(id) } }
        let own = await tasksByItem()[id] ?? []
        // One that has just ended is on its way to us with its file.
        for _ in 0..<15 where !drop && own.contains(where: { t in t.state == .completed && !state.withLock { $0.over.contains(t.taskIdentifier) } }) {
            try? await Task.sleep(for: .milliseconds(100))
        }
        var running = own.filter { $0.state != .completed }.sorted { $0.countOfBytesReceived < $1.countOfBytesReceived }
        if drop { running.forEach { $0.cancel() } } else {
            let got = running.reduce(0) { $0 + UInt64(clamping: $1.countOfBytesReceived) }
            if trying, got >= Self.much, state.withLock({ $0.findable == nil }), let at = running.firstIndex(where: { $0.countOfBytesReceived > 0 }) {
                // The one that has the least shows whether the others can be stopped without a loss.
                await leave(running.remove(at: at))
                guard state.withLock({ $0.findable != false }) else {
                    return appLog(level: "warn", message: "background: what a stopped task had can't be found, the system goes on with the rest")
                }
            }
            await withTaskGroup(of: Void.self) { group in
                for task in running { group.addTask { await self.leave(task) } }
            }
        }
        for (piece, file) in waiting() where piece.id == id {
            if drop { try? FileManager.default.removeItem(at: file) } else { await apply(piece, file) }
        }
        state.withLock { s in
            (s.got[id], s.seen[id]) = (nil, nil)
            // They may go on there without an answer; nothing here counts them any more.
            for t in own {
                s.over.insert(t.taskIdentifier)
                s.made[t.taskIdentifier] = nil
            }
        }
        await finish(id, stands: drop)
    }

    // ----- inside

    private func task(_ h: Handoff, _ r: HandoffRange, _ late: Bool) -> URLSessionDownloadTask? {
        guard let url = URL(string: r.url), let mark = try? JSONEncoder().encode(
            Piece(id: h.id, start: r.start, end: r.end, total: h.totalSize, version: h.ifRange, late: late ? true : nil)
        )
        else { return nil }
        var request = URLRequest(url: url)
        for header in r.headers { request.setValue(header.value, forHTTPHeaderField: header.name) }
        request.setValue("bytes=\(r.start)-\(r.end)", forHTTPHeaderField: "Range")
        // Compressed on the way, the bytes would be others than those asked for.
        request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
        if let tag = h.ifRange { request.setValue(tag, forHTTPHeaderField: "If-Range") }
        request.allowsCellularAccess = h.metered
        request.allowsExpensiveNetworkAccess = h.metered
        request.allowsConstrainedNetworkAccess = h.metered
        let task = session.downloadTask(with: request)
        task.taskDescription = String(decoding: mark, as: UTF8.self)
        state.withLock { $0.made[task.taskIdentifier] = task }
        task.countOfBytesClientExpectsToReceive = Int64(clamping: r.end - r.start + 1)
        return task
    }

    private func piece(_ task: URLSessionTask) -> Piece? { piece(task.taskDescription) }

    private func piece(_ mark: String?) -> Piece? { mark.flatMap { try? JSONDecoder().decode(Piece.self, from: Data($0.utf8)) } }

    /// What the system has. When it doesn't say so in time, what this run has given it.
    private func allTasks() async -> [URLSessionTask] {
        guard open() else { return [] }
        let session = session, was = state.withLock { $0.deaf }
        let all: [URLSessionTask]? = await Once.answer(within: was ? 0.3 : 2, or: nil) { answer in list(session) { answer($0) } }
        if was != (all == nil) { appLog(level: "info", message: "background: the system \(was ? "answers again" : "doesn't say what it has")") }
        return state.withLock { s in
            s.deaf = all == nil
            return all ?? Array(s.made.values)
        }
    }

    private func tasksByItem() async -> [String: [URLSessionTask]] {
        let all = await allTasks(), over = state.withLock { $0.over }
        return Dictionary(grouping: all.filter { piece($0) != nil && !over.contains($0.taskIdentifier) }) { piece($0)!.id }
    }

    /// Hand-overs without tasks and pieces are over, whatever happened to them. So are tasks of a
    /// download that isn't handed over any more: nobody wants their bytes.
    private func review() async {
        guard let core = state.withLock({ $0.core }) else { return }
        let tasks = await tasksByItem()
        let pieces = Set(waiting().map(\.0.id))
        let open = core.handoffs().map(\.id)
        for (id, own) in tasks where !open.contains(id) { own.forEach { $0.cancel() } }
        // Without an answer of the system it is known only of those that this run has made.
        for id in open where tasks[id] == nil && !pieces.contains(id) && !state.withLock({ $0.stopping.contains(id) || $0.making.contains(id) || $0.deaf && !$0.given.contains(id) }) {
            // The one before may have waited for the core for long, and this one has its tasks by now.
            if await tasksByItem()[id] != nil || state.withLock({ $0.making.contains(id) }) { continue }
            await finish(id)
        }
    }

    /// `stands`: Prism has it again but doesn't go on with it.
    private func finish(_ id: String, stands: Bool = false) async {
        defer { state.withLock { _ = $0.given.remove(id) } }
        guard let core = state.withLock({ $0.core }), core.handoffs().contains(where: { $0.id == id }) else { return }
        do {
            if stands { try await core.handoffCancel(id: id) } else { try await core.handoffFinish(id: id) }
        } catch { appLog(level: "warn", message: "a hand-over didn't end: \(error)") }
    }

    /// Stops a task and keeps what it has brought so far. The system answers only when it really could
    /// cancel it: one that ends in the same moment may never say a word.
    private func leave(_ task: URLSessionTask) async {
        guard let task = task as? URLSessionDownloadTask else { return task.cancel() }
        let had = task.countOfBytesReceived
        let data: Data? = await Once.answer(within: state.withLock { $0.deaf } ? 0.5 : 2, or: nil) { answer in cancel(task) { answer($0) } }
        let kept = piece(task).flatMap { keepRest(of: $0, task.response as? HTTPURLResponse, data) } != nil
        if had > 0 { state.withLock { $0.findable = kept } }
    }

    /// What a task that ended too early has brought: it can be a lot of data somebody paid for. The
    /// system leaves it in a temporary file and says which one only in its resume data; when it
    /// can't be found or doesn't fit, those bytes are downloaded again. Returns it as a piece.
    @discardableResult
    private func keepRest(of p: Piece, _ answer: HTTPURLResponse?, _ resumeData: Data?) -> (Piece, URL)? {
        guard let resumeData, let answer, let file = Leftover(resumeData: resumeData).file(), let length = size(file) else { return nil }
        let fits = AnswerCheck(p.start, p.end, p.total, p.version).hasBeginning(
            length: length, status: answer.statusCode, range: answer.value(forHTTPHeaderField: "Content-Range"),
            etag: answer.value(forHTTPHeaderField: "ETag"), modified: answer.value(forHTTPHeaderField: "Last-Modified"),
            encoding: answer.value(forHTTPHeaderField: "Content-Encoding")
        )
        guard fits else { return nil }
        do {
            return (p, try keep(file, start: p.start, end: p.start + length - 1, p))
        } catch {
            appLog(level: "warn", message: "a part from the system can't be kept: \(error)")
            return nil
        }
    }

    private func size(_ file: URL) -> UInt64? { (try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(UInt64.init) }

    /// Moves a file of the system among the pieces for the core.
    private func keep(_ file: URL, start: UInt64, end: UInt64, _ p: Piece) throws -> URL {
        let to = Folders.pieces.appendingPathComponent("\(start)-\(end)-\(p.total)-\(p.id)")
        try FileManager.default.createDirectory(at: Folders.pieces, withIntermediateDirectories: true)
        try? FileManager.default.removeItem(at: to)
        try FileManager.default.moveItem(at: file, to: to)
        return to
    }

    private func applyWaiting(patient: Bool = false) async {
        for (piece, file) in waiting() where !patient || state.withLock({ Self.now - ($0.full[file.lastPathComponent] ?? -60) > 15 }) { await apply(piece, file) }
    }

    private func apply(_ piece: Piece, _ file: URL) async {
        let name = file.lastPathComponent
        guard let core = state.withLock({ s -> Core? in
            guard s.core != nil, s.taking.insert(name).inserted else { return nil }
            return s.core
        }) else { return }
        defer { state.withLock { _ = $0.taking.remove(name) } }
        guard FileManager.default.fileExists(atPath: file.path) else { return }
        do {
            _ = try await core.handoffApply(id: piece.id, start: piece.start, path: file.path)
        } catch {
            appLog(level: "warn", message: "a piece from the system wasn't taken: \(error)")
            let full = Problem(error)?.fix == .freeSpace
            let times = state.withLock { s in
                let n = (s.failed[name] ?? 0) + 1
                s.failed[name] = n
                s.full[name] = full ? Self.now : nil
                return n
            }
            // It can be gigabytes the user paid for. With a full disk it waits until there is
            // room; after another error it gets one more chance, the next time Prism opens.
            if core.handoffs().contains(where: { $0.id == piece.id }), full || times < 2 {
                if full, times == 1 { state.withLock { $0.trouble }?(error) }
                return
            }
        }
        state.withLock { $0.full[name] = nil }
        try? FileManager.default.removeItem(at: file)
    }

    /// Pieces on the disk the core doesn't have yet: `<start>-<end>-<total>-<item>`.
    private func waiting() -> [(Piece, URL)] {
        let files = (try? FileManager.default.contentsOfDirectory(at: Folders.pieces, includingPropertiesForKeys: nil)) ?? []
        return files.compactMap { f in
            let parts = f.lastPathComponent.split(separator: "-", maxSplits: 3)
            guard parts.count == 4, let start = UInt64(parts[0]), let end = UInt64(parts[1]), let total = UInt64(parts[2]) else { return nil }
            return (Piece(id: String(parts[3]), start: start, end: end, total: total), f)
        }
    }

    /// Where in the whole download the file at `file` begins; nil when it isn't what was asked for.
    private func start(_ answer: HTTPURLResponse, _ file: URL, _ p: Piece) -> UInt64? {
        AnswerCheck(p.start, p.end, p.total, p.version).begin(
            length: size(file) ?? 0, status: answer.statusCode, range: answer.value(forHTTPHeaderField: "Content-Range"),
            etag: answer.value(forHTTPHeaderField: "ETag"), modified: answer.value(forHTTPHeaderField: "Last-Modified")
        )
    }

    func urlSession(_: URLSession, downloadTask task: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        guard let p = piece(task) else { return }
        guard let answer = task.response as? HTTPURLResponse, let start = start(answer, location, p) else {
            appLog(level: "info", message: "the server sent the system something else than was asked for")
            _ = state.withLock { $0.refused.insert(p.id) }
            return
        }
        var got = p
        got.start = start
        let kept: URL
        do {
            // The file is gone when this function returns, so it is moved first.
            kept = try keep(location, start: start, end: p.end, p)
        } catch {
            appLog(level: "warn", message: "a piece from the system can't be kept: \(error)")
            return
        }
        take(got, kept)
    }

    /// Gives a new piece to the core, then looks what is left of its download. Without a core it
    /// waits on the disk for `connect`.
    private func take(_ piece: Piece, _ file: URL) {
        guard state.withLock({ s in
            if s.core != nil { s.applying += 1 }
            return s.core != nil
        }) else { return }
        Task {
            await apply(piece, file)
            state.withLock { $0.applying -= 1 }
            await review()
            if state.withLock({ $0.front }) { await look() }
            settle()
        }
    }

    func urlSession(_: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        ended(task.taskIdentifier, task.taskDescription, task.response as? HTTPURLResponse, error.map { $0 as NSError })
    }

    func ended(_ number: Int, _ mark: String?, _ answer: HTTPURLResponse?, _ error: NSError?) {
        guard let p = piece(mark) else { return }
        let (applying, ours) = state.withLock { s in
            if let error, error.code != NSURLErrorCancelled { s.refused.insert(p.id) }
            s.over.insert(number)
            s.made[number] = nil
            s.got[p.id]?[number] = nil
            if s.got[p.id]?.isEmpty ?? false { s.got[p.id] = nil }
            return (s.applying > 0, s.stopping.contains(p.id))
        }
        // The system gave it up, or the user swiped Prism away, which ends everything it had.
        // What `stop` ends it keeps by itself.
        if let error, !ours, let rest = keepRest(of: p, answer, error.userInfo[NSURLSessionDownloadTaskResumeData] as? Data) {
            return take(rest.0, rest.1)
        }
        if error != nil || !applying { Task { await review() } }
    }

    func urlSession(
        _: URLSession, downloadTask task: URLSessionDownloadTask, didWriteData _: Int64, totalBytesWritten got: Int64,
        totalBytesExpectedToWrite _: Int64
    ) {
        guard let p = piece(task) else { return }
        let now = Self.now
        let (sum, tell) = state.withLock { s -> (UInt64, (@Sendable (String, UInt64) -> Void)?) in
            var parts = s.got[p.id] ?? [:]
            parts[task.taskIdentifier] = got
            s.got[p.id] = parts
            guard now - s.told[p.id, default: 0] >= 0.25 else { return (0, nil) }
            s.told[p.id] = now
            return (UInt64(clamping: parts.values.reduce(0, +)), s.progress)
        }
        tell?(p.id, sum)
    }

    func urlSessionDidFinishEvents(forBackgroundURLSession _: URLSession) {
        state.withLock {
            $0.applying += 1
            $0.toldAll = true
        }
        Task {
            // The core may still be starting; the system gives us about half a minute.
            for _ in 0..<40 where state.withLock({ $0.core == nil }) { try? await Task.sleep(for: .milliseconds(500)) }
            await applyWaiting()
            await review()
            state.withLock { $0.applying -= 1 }
            settle()
        }
    }

    private func settle() {
        let done = state.withLock { s -> [@Sendable () -> Void] in
            guard s.applying == 0, s.toldAll, !s.done.isEmpty else { return [] }
            defer { (s.done, s.toldAll) = ([], false) }
            return s.done
        }
        guard !done.isEmpty else { return }
        DispatchQueue.main.async { done.forEach { $0() } }
    }
}

/// Whether an answer has the bytes that were asked for. A server can ignore `If-Range` and send a
/// part of a newer file: a 206 with the right length and the wrong content.
nonisolated struct AnswerCheck {
    let start: UInt64
    let end: UInt64
    let total: UInt64
    let version: String?

    init(_ start: UInt64, _ end: UInt64, _ total: UInt64, _ version: String?) { (self.start, self.end, self.total, self.version) = (start, end, total, version) }

    /// The first byte of the file the answer was saved to, nil when it can't be used. The system
    /// continues a broken connection by itself: the answer then is about the rest only, and the
    /// file has the beginning too.
    func begin(length: UInt64, status: Int, range: String?, etag: String?, modified: String?) -> UInt64? {
        guard length > 0, same(etag, modified) else { return nil }
        if status == 200 { return start == 0 && end + 1 == total && length == total ? 0 : nil }
        guard status == 206, let (from, to) = part(range) else { return nil }
        if length == to - start + 1 { return start }
        return length == to - from + 1 ? from : nil
    }

    /// The file of a task that was stopped: only the beginning of what was asked for. Its length
    /// proves nothing, so everything else must be clear.
    func hasBeginning(length: UInt64, status: Int, range: String?, etag: String?, modified: String?, encoding: String?) -> Bool {
        guard length > 0, status == 206, same(etag, modified), ["", "identity"].contains(encoding?.lowercased() ?? ""), let (from, to) = part(range) else { return false }
        return from == start && length <= to - start + 1
    }

    /// The bytes an answer says it has, when they are some of those asked for.
    private func part(_ range: String?) -> (UInt64, UInt64)? {
        guard let range = range?.lowercased(), range.hasPrefix("bytes") else { return nil }
        let n = range.dropFirst(5).split(whereSeparator: { " =-/".contains($0) }).map { UInt64($0) }
        guard n.count == 3, let from = n[0], let to = n[1], n[2] == total, start <= from, from <= to, to <= end else { return nil }
        return (from, to)
    }

    /// Only what both sides say can differ.
    private func same(_ etag: String?, _ modified: String?) -> Bool {
        guard let version else { return true }
        if version.hasPrefix("\"") { return etag.map { $0.hasPrefix("W/") || $0 == version } ?? true }
        return modified.map { $0 == version } ?? true
    }
}

/// Finds the file a stopped task has left. Resume data is a property list, plain or a keyed
/// archive; in both the name stands as a text of its own.
nonisolated struct Leftover {
    let name: String?

    init(resumeData: Data) {
        let plist = try? PropertyListSerialization.propertyList(from: resumeData, format: nil)
        name = plist.flatMap { Self.find($0, 0) }
    }

    private static func find(_ value: Any, _ depth: Int) -> String? {
        guard depth < 8 else { return nil }
        switch value {
        case let text as String:
            let last = (text as NSString).lastPathComponent
            return last.hasPrefix("CFNetworkDownload_") && last.hasSuffix(".tmp") ? last : nil
        case let list as [Any]: return list.lazy.compactMap { find($0, depth + 1) }.first
        case let dictionary as [String: Any]: return dictionary.values.lazy.compactMap { find($0, depth + 1) }.first
        default: return nil
        }
    }

    /// Where iOS puts it: our temporary folder, or that of its own downloader.
    func file() -> URL? {
        guard let name else { return nil }
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        return [FileManager.default.temporaryDirectory, caches.appendingPathComponent("com.apple.nsurlsessiond/Downloads/\(AppFiles.bundleID)", isDirectory: true)]
            .map { $0.appendingPathComponent(name) }.first { FileManager.default.fileExists(atPath: $0.path) }
    }
}
