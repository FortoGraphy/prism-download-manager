import Foundation
import Observation
import PrismCore
import PrismShared
import SwiftUI

/// How far one download is. A row reads its own, so progress redraws only the rows on the screen.
@Observable
final class Live {
    fileprivate(set) var progress: Progress?

    /// For a view that may be out of sight: then it gets the last value and isn't drawn again with
    /// every new one.
    func progress(_ seen: Bool) -> Progress? { seen ? progress : _progress }

    /// Bytes per second, one value a second, the newest last; at most a minute.
    fileprivate(set) var speeds: [UInt64] = []
    @ObservationIgnored fileprivate var lastSpeed: TimeInterval = 0
}

/// A running download with its place under the prism.
nonisolated struct Beam: Identifiable, Equatable, Sendable {
    var id: String
    /// Its colour: `Theme.ray`. It keeps it for the whole run.
    var ray: Int
}

/// The state of the whole app: what the core has, kept current by its events.
///
/// Read it in views with `@Environment(PrismStore.self)`. Change things through `core`:
/// `await store.run { try $0.setSetting(…) }` for the plain calls, `try await store.core?.share(…)`
/// for the async ones. The change itself comes back as an event.
@Observable
final class PrismStore {
    enum Phase: Equatable {
        case starting
        case ready
        case failed(Problem)
    }

    struct MobileData: Identifiable, Equatable {
        var ids: [String]
        var size: UInt64?
        /// Always the same: when more downloads join in, the open sheet changes and stays.
        var id: String { "mobileData" }
        /// The core has said they wait for Wi-Fi. From then on the question is over when they don't.
        var waits = false
    }

    private(set) var phase = Phase.starting
    /// nil until the core runs.
    private(set) var core: Core?

    /// The whole list, also what is in the trash, in the core's order.
    private(set) var items: [Item] = []
    private(set) var categories: [Category] = []
    private(set) var queues: [Queue] = []
    private(set) var settings: AppSettings?
    private(set) var activity = Activity.none

    /// For a view that may be out of sight, as `Live.progress(_:)`.
    func activity(_ seen: Bool) -> Activity { seen ? activity : _activity }

    /// What the bar of the app says about downloads. Changes only when that does, not with every byte.
    private(set) var glance = Glance()

    nonisolated struct Glance: Equatable, Sendable {
        var count: UInt32 = 0
        /// Whole percent of all of it; nil: not known.
        var percent: Int?

        init() {}
        init(_ a: Activity) {
            count = a.downloading
            if let total = a.total, total > 0 { percent = Int(min(100, Double(a.done) / Double(total) * 100)) }
        }
    }

    private func glanced() {
        let now = Glance(activity)
        if now != glance { glance = now }
    }

    /// As the core says it, and the pace it still counts for downloads that wait for their next try.
    @ObservationIgnored private var said = Activity.none
    @ObservationIgnored private var stuck: [String: UInt64] = [:]
    private(set) var seeding: [Seed] = []
    private(set) var mediaJobs: [MediaJob] = []
    /// The first four running downloads.
    private(set) var beams: [Beam] = []

    /// Big downloads that wait for a yes to mobile data. The core keeps the question until it is
    /// answered or they wait no more.
    private(set) var mobileData: MobileData?
    /// What was shared to Prism and isn't over: still being read, a question nobody answered, a
    /// failure. The home screen shows them (`OpenShares`).
    private(set) var shares: [ShareUpdate] = []
    /// The screen that shows it sets it back to nil.
    var announcement: Announcement?

    /// The phone's connection, for "Wi-Fi" next to the prism.
    private(set) var link = Reach.wifi

    @ObservationIgnored private var places: [String: Int] = [:]
    @ObservationIgnored private var lives: [String: Live] = [:]
    @ObservationIgnored private var listeners: [UUID: AsyncStream<Event>.Continuation] = [:]
    @ObservationIgnored let pipe = EventPipe()
    /// Every event right after it is in the store; for the app itself.
    @ObservationIgnored var heard: (Event) -> Void = { _ in }
    /// Screens open about one download; the player can stand over its details.
    @ObservationIgnored private var open: [String: Int] = [:]
    /// The number of the last reading of the whole list.
    @ObservationIgnored private var reading = 0
    /// Readings of the settings: the last one begun, and the one that `settings` come from.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var known = 0

    init() {}

    // ----- start

    /// Starts the core off the main thread. Again after a failure.
    func start(_ config: StartConfig) async {
        guard core == nil else { return }
        phase = .starting
        do {
            let pipe = pipe
            let (core, first) = try await Task.detached(priority: .userInitiated) {
                let core = try startPrism(config: config, listener: pipe)
                return (core, core.snapshot())
            }.value
            self.core = core
            asked += 1
            take(first, turn: asked)
            listen()
            phase = .ready
        } catch {
            phase = .failed(Problem(error) ?? Problem(tk("Something went wrong. Try it again."), fix: .retry))
        }
    }

    /// Prism is on the screen, or not; then news about progress comes less often.
    func seen(_ now: Bool) { pipe.seen(now) }

    private func listen() { pipe.connect { [weak self] in self?.apply($0, $1) } }

    // ----- reading

    func item(_ id: String) -> Item? {
        // Through `items`, so a view that reads it follows the change.
        guard let at = place(id) else { return nil }
        return items[at]
    }

    func live(_ id: String) -> Live {
        if let l = lives[id] { return l }
        let l = Live()
        lives[id] = l
        return l
    }

    func category(_ id: String) -> Category? { categories.first { $0.id == id } }

    /// Every event of the core, for screens with a course of their own (the grabber, Prism Send,
    /// an open sheet): `for await event in store.events() { … }` in `.task`.
    func events() -> AsyncStream<Event> {
        let id = UUID()
        return AsyncStream { c in
            listeners[id] = c
            c.onTermination = { [weak self] _ in
                Task { @MainActor in self?.listeners[id] = nil }
            }
        }
    }

    // ----- calling the core

    /// A screen about this download has opened or closed: while one is open the core doesn't take
    /// it out of the list. The view does it with `.staysInList(id)`.
    func shown(_ id: String, _ now: Bool) {
        let before = open[id] ?? 0
        let after = max(0, before + (now ? 1 : -1))
        open[id] = after == 0 ? nil : after
        if (before == 0) != (after == 0) { core?.showItem(id: id, open: now) }
    }

    /// A plain call of the core, off the main thread: some of them write to the disk.
    @discardableResult
    func run<T: Sendable>(_ body: @escaping @Sendable (Core) throws -> T) async throws -> T {
        guard let core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
        return try await Task.detached(priority: .userInitiated) { try body(core) }.value
    }

    /// Starts work with files. What had failed with one of them before is over with that.
    @discardableResult
    func media(_ paths: [String], _ work: @escaping @Sendable (Core) throws -> [MediaJob]) async throws -> [MediaJob] {
        // Looked for before: the new one can fail in the same moment, and that has to be seen.
        let over = mediaJobs.filter { $0.state == .failed && !Set($0.inputs).isDisjoint(with: paths) }.map(\.id)
        let new = try await run(work)
        // It has begun: a row that couldn't be taken away is no reason to say that something went wrong.
        try? await dismiss(over)
        return new
    }

    /// Takes work with files that is over off the list. No event tells about it, so the answer of the core
    /// does; only these go, because the others in it can already be older than what is here.
    func dismiss(_ ids: [String], _ animation: Animation? = nil) async throws {
        guard !ids.isEmpty else { return }
        let left = try await run { core in ids.map { core.mediaDismiss(id: $0) }.last ?? [] }
        let gone = Set(ids).subtracting(left.map(\.id))
        withAnimation(animation) { mediaJobs.removeAll { gone.contains($0.id) } }
    }

    /// Changes a setting by its path in the settings schema ("mobile.haptics", "appearance.theme").
    func set(_ path: String, _ value: SettingValue) async throws {
        let json = value.json
        // The answer isn't used: when two changes overlap, the one that began first can come back
        // last, and its settings don't know about the other one.
        try await run { _ = try $0.setSetting(path: path, value: json) }
        await readSettings()
    }

    /// The settings as they are now. A reading that began later knows at least as much, so an
    /// older one never replaces it.
    private func readSettings() async {
        guard let core else { return }
        asked += 1
        let mine = asked
        let s = await Task.detached(priority: .userInitiated) { core.settings() }.value
        guard mine > known else { return }
        known = mine
        if s != settings { settings = s }
    }

    func take(link: Reach) { if link != self.link { self.link = link } }

    /// How much of a download the system has on top of what the core knows; that learns of it only
    /// at the end of a piece. In that moment it is in neither number, so it never goes back.
    func system(_ id: String, _ more: UInt64) {
        guard let i = item(id), i.hold == .system, let size = i.size, size > 0 else { return }
        let done = max(i.downloaded + more, live(id).progress?.downloaded ?? 0)
        live(id).progress = Progress(
            id: id, status: .downloading, downloaded: min(done, size), size: size, speed: 0, etaSecs: nil, connections: 0, detail: nil, fraction: nil
        )
    }

    /// What was known about it while it ran isn't true any more.
    private func forget(_ i: Item) {
        guard !i.status.isActive else { return }
        if i.hold == .system, let p = lives[i.id]?.progress, p.speed == 0, p.downloaded > i.downloaded { return }
        lives[i.id]?.progress = nil
    }

    /// The core has the answer about these.
    func answered(_ ids: [String]) {
        if mobileData?.ids.allSatisfy(ids.contains) ?? false { mobileData = nil }
    }

    // ----- events

    /// The first one of two with the same ID: such a list would be wrong, but not a reason to end.
    private static func places(_ items: [Item]) -> [String: Int] { Dictionary(items.enumerated().map { ($1.id, $0) }) { first, _ in first } }

    private func place(_ id: String) -> Int? {
        let list = items
        if let at = places[id], at < list.count, list[at].id == id { return at }
        guard let at = list.firstIndex(where: { $0.id == id }) else { return nil }
        places[id] = at
        return at
    }

    /// `turn`: when the snapshot was begun among the readings of the settings (`readSettings`).
    private func take(_ s: Snapshot, turn: Int) {
        items = s.items
        places = Self.places(s.items)
        categories = s.categories
        queues = s.queues
        if turn > known {
            known = turn
            settings = s.settings
        }
        said = s.activity
        stuck = Dictionary(s.progress.filter { $0.status == .retrying }.map { ($0.id, $0.speed) }) { first, _ in first }
        activity = said.without(stuck.values.reduce(0, &+))
        glanced()
        seeding = s.seeding
        mediaJobs = s.mediaJobs
        shares = s.shares
        mobileData = s.mobileDataQuestion.map { MobileData(ids: $0.ids, size: $0.size) }
        checkMobileData()
        for (id, live) in lives where !s.progress.contains(where: { $0.id == id }) { live.progress = nil }
        for p in s.progress { live(p.id).progress = p.honest }
        lightBeams()
    }

    private func reload() {
        guard let core else { return }
        // What happens while the list is read is applied on top of it. Applied before, it would be
        // taken back by the list, which is older by then.
        pipe.hold()
        reading += 1
        asked += 1
        let (mine, turn) = (reading, asked)
        Task {
            let s = await Task.detached { core.snapshot() }.value
            // Another one was begun meanwhile; its list is the newer one.
            guard mine == reading else { return }
            take(s, turn: turn)
            listen()
        }
    }

    private func apply(_ events: [Event], _ progress: [Progress]) {
        var changed = false
        for event in events {
            switch event {
            case .reload: reload()
            case .itemsAdded(let new):
                changed = true
                for i in new where place(i.id) == nil {
                    places[i.id] = items.count
                    items.append(i)
                }
            case .itemsChanged(let new):
                changed = true
                for i in new {
                    if let at = place(i.id) {
                        if items[at] != i { items[at] = i }
                    } else {
                        places[i.id] = items.count
                        items.append(i)
                    }
                    forget(i)
                }
            case .itemsRemoved(let ids):
                changed = true
                let gone = Set(ids)
                items.removeAll { gone.contains($0.id) }
                places = Self.places(items)
                for id in ids { lives[id] = nil }
            case .holdsChanged(let holds):
                changed = true
                // A link that isn't read yet isn't in it: its own row says what it waits for.
                for at in items.indices where items[at].hold != holds[items[at].id] && !(items[at].isLink && holds[items[at].id] == nil) {
                    items[at].hold = holds[items[at].id]
                    forget(items[at])
                }
            case .activity(let a): said = a
            case .queuesChanged(let q): queues = q
            case .categoriesChanged(let c): categories = c
            case .settingsChanged(let s):
                // On its way here it may have become older than what `set` has read.
                if core == nil { settings = s } else { Task { await readSettings() } }
            case .seeding(let list): seeding = list
            case .mediaJob(let job):
                if let at = mediaJobs.firstIndex(where: { $0.id == job.id }) { mediaJobs[at] = job } else { mediaJobs.append(job) }
            case .mobileDataQuestion(let ids, let size):
                // Without any the core takes the question back: abroad a yes doesn't help.
                mobileData = ids.isEmpty ? nil : MobileData(ids: ids, size: size)
            case .sharesChanged(let list): if list != shares { shares = list }
            case .announcement(let a): announcement = a
            default: break
            }
        }
        if changed || mobileData?.waits == false { checkMobileData() }
        let now = ProcessInfo.processInfo.systemUptime
        for p in progress {
            // The download ended meanwhile: its row must not go back to an old number.
            // Neither must one the system has now; that is told by `system`.
            guard let i = place(p.id).map({ items[$0] }), i.hold != .system,
                  i.status.isActive || p.status.isActive && i.status == .queued else { continue }
            let l = live(p.id)
            stuck[p.id] = p.status == .retrying ? p.speed : nil
            let p = p.honest
            if l.progress != p { l.progress = p }
            if now - l.lastSpeed >= 1 {
                l.lastSpeed = now
                l.speeds = l.speeds.suffix(59) + [p.speed]
            }
        }
        if changed {
            lightBeams()
            stuck = stuck.filter { item($0.key)?.isRunning == true }
        }
        let moving = said.without(stuck.values.reduce(0, &+))
        if moving != activity { activity = moving }
        glanced()
        for event in events {
            heard(event)
            for c in listeners.values { c.yield(event) }
        }
    }

    /// Wi-Fi came back, or the downloads are gone: nothing to ask any more.
    private func checkMobileData() {
        guard let ask = mobileData else { return }
        let wait = ask.ids.contains { item($0)?.hold == .wifi }
        if wait, !ask.waits { mobileData?.waits = true }
        if !wait, ask.waits { mobileData = nil }
    }

    /// A download keeps its colour while it runs; a new one takes a free one.
    private func lightBeams() {
        // Those that began at once in the order the person gave them.
        var running = items.filter { $0.isRunning }.sorted(by: ListLens.cameBefore)
        // It is being downloaded, whoever does it.
        running += items.filter { $0.hold == .system && !$0.trashed && $0.status == .queued }.sorted(by: ListLens.cameBefore)
        var next = beams.filter { b in running.contains { $0.id == b.id } }
        for i in running where next.count < 4 && !next.contains(where: { $0.id == i.id }) {
            let ray = (0..<4).first { r in !next.contains { $0.ray == r } } ?? 0
            next.append(Beam(id: i.id, ray: ray))
        }
        if next != beams { beams = next }
    }

    // ----- for previews and tests

#if DEBUG || PRISM_GALLERY
    /// A store that shows these things without a core. Never used by the app itself.
    static func showing(
        items: [Item], progress: [Progress] = [], activity: Activity = .none, categories: [Category] = [], settings: AppSettings? = nil,
        core: Core? = nil
    ) -> PrismStore {
        let s = PrismStore()
        s.core = core
        s.take(Snapshot(
            items: items, categories: categories, queues: [], settings: settings ?? .preview,
            progress: progress, seeding: [], mediaJobs: [], activity: activity
        ), turn: 1)
        s.phase = .ready
        return s
    }

    /// For tests: as if the core had said it.
    func hear(_ events: [Event], _ progress: [Progress] = []) { apply(events, progress) }
#endif
}

/// A value for `PrismStore.set`, sent to the core as JSON.
nonisolated enum SettingValue: Sendable, ExpressibleByStringLiteral, ExpressibleByBooleanLiteral, ExpressibleByIntegerLiteral {
    case text(String)
    case flag(Bool)
    case number(Double)
    /// As it stands in the schema's choices.
    case json(String)

    init(stringLiteral value: String) { self = .text(value) }
    init(booleanLiteral value: Bool) { self = .flag(value) }
    init(integerLiteral value: Int) { self = .number(Double(value)) }

    var json: String {
        switch self {
        case .text(let s):
            let data = try? JSONSerialization.data(withJSONObject: [s])
            let list = data.flatMap { String(data: $0, encoding: .utf8) } ?? "[\"\"]"
            return String(list.dropFirst().dropLast())
        case .flag(let b): return b ? "true" : "false"
        case .number(let n): return n == n.rounded() && abs(n) < 1e15 ? String(Int64(n)) : String(n)
        case .json(let j): return j
        }
    }
}

nonisolated extension PrismCore.Progress {
    /// While it waits for its next try nothing comes, and nobody knows when it would be done. The core
    /// still tells the pace of the last seconds. And when it comes again, a note about the next try
    /// belongs to one of its connections and not to the download.
    var honest: Self {
        var p = self
        if status == .retrying { (p.speed, p.etaSecs) = (0, nil) } else if status == .downloading, speed > 0 { p.detail = nil }
        return p
    }
}

nonisolated extension Activity {
    /// Without the pace of the downloads that only wait for their next try.
    func without(_ speed: UInt64) -> Activity {
        guard speed > 0 else { return self }
        var a = self
        a.speed -= min(a.speed, speed)
        // Not the core's time any more: it counted with that pace.
        a.etaSecs = a.speed > 0 ? total.map { $0 - min($0, done) }.map { $0 / a.speed } : nil
        return a
    }
}

extension Activity {
    static let none = Activity(
        downloading: 0, queued: 0, waiting: 0, seeding: 0, speed: 0, uploadSpeed: 0, done: 0, total: nil, etaSecs: nil, single: nil,
        needsBackground: false
    )
}
