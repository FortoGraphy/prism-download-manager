import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

/// A core that only knows hand-overs and writes down what it is asked for.
nonisolated private final class FakeCore: PrismCore.Prism, @unchecked Sendable {
    struct State {
        var open: [Handoff] = []
        /// What `handoff` gives when the download isn't handed over yet.
        var offered: [Handoff] = []
        var log: [String] = []
        var error: PrismError?
        var delay = Duration.zero
        /// Of these it takes longer to stop.
        var slow: [String: Duration] = [:]
        var lists: [[Item]] = []
        /// It doesn't let go of anything.
        var keeps = false
    }

    let state = Locked(State())

    init(open: [Handoff] = [], offered: [Handoff] = [], error: PrismError? = nil, delay: Duration = .zero) {
        super.init(noHandle: NoHandle())
        state.withLock { $0 = State(open: open, offered: offered, error: error, delay: delay) }
    }

    required init(unsafeFromHandle handle: UInt64) { super.init(unsafeFromHandle: handle) }

    var log: [String] { state.withLock { $0.log } }
    private func note(_ text: String) { state.withLock { $0.log.append(text) } }

    override func handoffs() -> [Handoff] { state.withLock { $0.open } }
    override func handoffCandidates() -> [String] { state.withLock { $0.offered.map(\.id) } }

    override func handoff(id: String) async throws -> Handoff? {
        let (found, delay) = state.withLock { s in
            let h = s.keeps ? nil : s.offered.first { $0.id == id }
            if let h { s.open.append(h) }
            return (h, s.slow[id] ?? s.delay)
        }
        try await Task.sleep(for: delay)
        note("given \(id)")
        return found
    }

    override func handoffApply(id: String, start: UInt64, path: String) async throws -> UInt64 {
        let (error, delay) = state.withLock { ($0.error, $0.delay) }
        let size = (try? Data(contentsOf: URL(fileURLWithPath: path)).count) ?? -1
        try await Task.sleep(for: delay)
        note("piece \(id) \(start)+\(size)")
        if let error { throw error }
        return 0
    }

    override func pauseItems(ids: [String]) { note("pause \(ids.joined(separator: " "))") }

    override func setConnection(connection: Connection) { note("connection") }
    override func setPower(power: Power) { note("power") }

    /// The lists in their order, each a little later than it was asked for.
    override func snapshot() -> Snapshot {
        let items = state.withLock { $0.lists.isEmpty ? [] : $0.lists.removeFirst() }
        Thread.sleep(forTimeInterval: 0.3)
        return Snapshot(
            items: items, categories: [], queues: [], settings: .preview, progress: [], seeding: [], mediaJobs: [], activity: .none
        )
    }

    override func handoffFinish(id: String) async throws {
        note("finish \(id)")
        state.withLock { s in s.open.removeAll { $0.id == id } }
    }

    override func handoffCancel(id: String) async throws {
        note("cancel \(id)")
        state.withLock { s in s.open.removeAll { $0.id == id } }
    }
}

private let full = PrismError.Failed(text: CoreText(key: "Not enough free space.", args: [:], count: nil), detail: nil, fix: .freeSpace)
private let wrong = PrismError.Failed(text: CoreText(key: "The file has changed.", args: [:], count: nil), detail: nil, fix: .restart)

/// What becomes of the bytes the system has downloaded.
@MainActor
final class SystemDownloadsTests: XCTestCase {
    /// The simulator keeps the tasks of earlier runs, without their marks, until there is no room for new ones.
    override class func setUp() {
        super.setUp()
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)
        for c in caches { try? FileManager.default.removeItem(at: c.appendingPathComponent("isim-nsurlsessiond")) }
    }

    override func setUp() async throws {
        try? FileManager.default.removeItem(at: Folders.pieces)
        try FileManager.default.createDirectory(at: Folders.pieces, withIntermediateDirectories: true)
    }

    private func handoff(_ id: String) -> Handoff {
        // Nobody listens there.
        let range = HandoffRange(index: 0, url: "http://127.0.0.1:9/a", headers: [], start: 0, end: 9)
        return Handoff(id: id, fileName: "a", totalSize: 10, downloaded: 0, ifRange: nil, metered: true, ranges: [range])
    }

    private func piece(_ id: String) throws -> URL {
        let file = Folders.pieces.appendingPathComponent("0-9-10-\(id)")
        try Data(repeating: 7, count: 10).write(to: file)
        return file
    }

    private func exists(_ file: URL) -> Bool { FileManager.default.fileExists(atPath: file.path) }

    func testAPieceWaitsForRoomOnTheDisk() async throws {
        let core = FakeCore(open: [handoff("a")], error: full)
        let file = try piece("a")
        let system = SystemDownloads()
        let told = Locked(0)
        await system.connect(core, progress: { _, _ in }, trouble: { _ in told.withLock { $0 += 1 } })
        for _ in 0..<3 { await system.takeBack() }
        XCTAssertTrue(exists(file), "gigabytes the user may have paid for")
        XCTAssertFalse(core.log.contains("finish a"), "it would be downloaded again")
        XCTAssertEqual(told.withLock { $0 }, 1, "said once")
        core.state.withLock { $0.error = nil }
        await system.takeBack()
        XCTAssertFalse(exists(file))
        XCTAssertEqual(core.log.last, "finish a")
    }

    func testAWrongPieceDoesntStay() async throws {
        let core = FakeCore(open: [handoff("a")], error: wrong)
        let file = try piece("a")
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        XCTAssertTrue(exists(file))
        await system.takeBack()
        XCTAssertFalse(exists(file))
        XCTAssertEqual(core.log.last, "finish a", "Prism goes on with it")
    }

    func testAPieceOfADeletedDownloadGoes() async throws {
        let file = try piece("a")
        await SystemDownloads().connect(FakeCore(error: wrong), progress: { _, _ in }, trouble: { _ in })
        XCTAssertFalse(exists(file))
    }

    /// After Prism slept the system may never say again what it has. The user mustn't notice: opened, Prism
    /// goes on by itself.
    func testASystemThatDoesntAnswerIsLeftAlone() async throws {
        let core = FakeCore(offered: [handoff("a"), handoff("b")])
        let answers = Locked(true)
        let system = SystemDownloads(list: { session, answer in if answers.withLock({ $0 }) { session.getAllTasks(completionHandler: answer) } })
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        let taken = await system.handOver()
        XCTAssertEqual(taken.all, 2)
        system.behind(true)
        answers.withLock { $0 = false }
        system.behind(false)
        let begun = ContinuousClock.now
        await system.takeBack()
        XCTAssertLessThan(ContinuousClock.now - begun, .seconds(6))
        XCTAssertEqual(core.log.suffix(2).sorted(), ["finish a", "finish b"])
        XCTAssertFalse(system.has("a") || system.has("b"))
    }

    /// Nor does it always let go of a task. A pause and a delete wait for that only for a moment.
    func testAPauseDoesntWaitForTheSystem() async throws {
        let item = Sample.item("a", "a", status: .queued)
        let core = FakeCore(offered: [handoff("a")])
        let system = SystemDownloads(list: { _, _ in }, cancel: { _, _ in })
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        let actions = Actions(store: .showing(items: [item], core: core), notices: Notices(), system: system)
        await system.handOver()
        let begun = ContinuousClock.now
        await actions.pause(["a"])
        XCTAssertLessThan(ContinuousClock.now - begun, .seconds(6))
        XCTAssertEqual(core.log, ["given a", "finish a", "pause a"])
    }

    /// Left from the run before, and the system doesn't say whether it still has it: after a while Prism goes on.
    func testAnOldOneNobodyKnowsAboutGoesOn() async throws {
        let core = FakeCore(open: [handoff("a")])
        let system = SystemDownloads(list: { _, _ in })
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        await system.takeBack()
        XCTAssertEqual(core.log, [], "it may still be on its way")
        for _ in 0..<100 where core.log.isEmpty { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(core.log, ["finish a"])
    }

    /// What Prism takes back while it is on the screen, and when.
    func testWhatComesBackOnTheScreen() {
        let mb: UInt64 = 1 << 20
        func back(_ still: TimeInterval, _ change: (inout SystemDownloads.Standing) -> Void) -> Bool {
            var s = SystemDownloads.Standing(got: 100 * mb, all: 400 * mb)
            change(&s)
            return s.back(still)
        }
        XCTAssertTrue(back(0) { _ in }, "Prism is faster, and the bytes stay")
        XCTAssertFalse(back(3) { $0.findable = false }, "they would be lost")
        XCTAssertTrue(back(8) { $0.findable = false }, "but it doesn't move")
        XCTAssertTrue(back(0) { ($0.findable, $0.got) = (false, mb) }, "hardly begun")
        XCTAssertFalse(back(1) { $0.arrives = true })
        XCTAssertTrue(back(4) { $0.arrives = true }, "it never came")
        XCTAssertFalse(back(60) { $0.waits = true }, "the disk is full")
        XCTAssertTrue(back(0) { $0.runs = false })
        XCTAssertFalse(back(2) { ($0.runs, $0.unknown) = (false, true) })
        XCTAssertFalse(back(10) { $0.front = false }, "Settings give it to the system")
        XCTAssertTrue(back(15) { $0.front = false })
        XCTAssertTrue(back(0) { ($0.front, $0.late) = (false, true) })
    }

    /// Every byte is asked for once, and no range is so big that all of it waits for one connection.
    func testABigRangeIsDivided() {
        func range(_ start: UInt64, _ end: UInt64) -> HandoffRange { HandoffRange(index: 0, url: "", headers: [], start: start, end: end) }
        func shape(_ r: [HandoffRange]) -> [[UInt64]] { r.map { [$0.start, $0.end] } }
        let mb: UInt64 = 1 << 20
        let given = [range(0, mb - 1), range(5 * mb, 165 * mb - 1), range(170 * mb, 171 * mb)]
        let parts = SystemDownloads.divide(given, most: 8)
        XCTAssertEqual(parts.count, 8)
        var next = 5 * mb
        for p in parts.dropFirst().dropLast() {
            XCTAssertEqual(p.start, next)
            XCTAssertLessThanOrEqual(p.end - p.start, 41 * mb)
            next = p.end + 1
        }
        XCTAssertEqual(next, 165 * mb)
        XCTAssertEqual(shape(SystemDownloads.divide(given, most: 2)), shape(given))
        XCTAssertEqual(shape(SystemDownloads.divide([range(0, 16 * mb - 1)], most: 8)), [[0, 16 * mb - 1]], "small ones stay whole")
        XCTAssertEqual(shape(SystemDownloads.divide([], most: 8)), [])
        XCTAssertEqual(shape(SystemDownloads.divide([range(9, 3)], most: 8)), [[9, 3]])
    }

    /// Swiping Prism away ends everything the system had; what it had downloaded comes with the
    /// error, and mustn't be downloaded again.
    func testWhatAnEndedTaskHadIsKept() async throws {
        let core = FakeCore(open: [handoff("a")])
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        core.state.withLock { $0.open = [handoff("a")]; $0.log = [] }
        let name = "CFNetworkDownload_\(UUID().uuidString).tmp"
        try Data(repeating: 7, count: 6).write(to: FileManager.default.temporaryDirectory.appendingPathComponent(name))
        let resume = try PropertyListSerialization.data(fromPropertyList: ["NSURLSessionResumeInfoTempFileName": name], format: .binary, options: 0)
        let mark = #"{"id":"a","start":0,"end":9,"total":10}"#
        let answer = HTTPURLResponse(url: URL(string: "http://127.0.0.1:9/a")!, statusCode: 206, httpVersion: nil, headerFields: ["Content-Range": "bytes 0-9/10"])
        let error = NSError(domain: NSURLErrorDomain, code: NSURLErrorCancelled, userInfo: [NSURLSessionDownloadTaskResumeData: resume])
        system.ended(991, mark, answer, error)
        for _ in 0..<40 where !core.log.contains("finish a") { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertEqual(core.log, ["piece a 0+6", "finish a"])
    }

    /// Prism comes back to the screen and takes a download from the system; at the same time the
    /// user pauses it. The pause counts only once the core has the download again.
    func testAPauseWaitsForTheTakingBack() async throws {
        let core = FakeCore(open: [handoff("a")], delay: .milliseconds(300))
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        core.state.withLock { $0.open = [handoff("a")]; $0.log = [] }
        _ = try piece("a")
        let first = Task { await system.stop("a") }
        try await Task.sleep(for: .milliseconds(100))
        await system.stop("a")
        XCTAssertTrue(core.log.contains("finish a"), "\(core.log)")
        await first.value
    }

    /// The core has let go of a download, but the system doesn't have its tasks yet: whoever looks
    /// in that moment must not take it for one the system is done with.
    func testComingBackWhileItIsHandedOver() async throws {
        let core = FakeCore(offered: [handoff("a")], delay: .milliseconds(400))
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        let leaving = Task { await system.handOver() }
        try await Task.sleep(for: .milliseconds(150))
        await system.takeBack()
        await leaving.value
        XCTAssertEqual(core.log, ["given a", "finish a"])
    }

    /// The user pauses a download that is just going to the system. The list doesn't say so yet,
    /// and the core pauses only what it has.
    func testAPauseWhileItIsHandedOver() async throws {
        let item = Sample.item("a", "a", status: .downloading)
        let core = FakeCore(offered: [handoff("a")], delay: .milliseconds(400))
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        let actions = Actions(store: .showing(items: [item], core: core), notices: Notices(), system: system)
        let leaving = Task { await system.handOver() }
        try await Task.sleep(for: .milliseconds(150))
        await actions.pause(["a"])
        await leaving.value
        XCTAssertEqual(core.log, ["given a", "finish a", "pause a"])
        XCTAssertFalse(system.has("a"))
    }

    /// What the user is just doing something with isn't given to the system, also when two such
    /// things overlap.
    func testWhatTheUserHoldsStaysHere() async throws {
        let core = FakeCore(offered: [handoff("a")])
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        system.keep(["a"])
        system.keep(["a"])
        system.free(["a"])
        let none = await system.handOver()
        XCTAssertEqual(none.all, 0)
        XCTAssertEqual(core.log, [])
        system.free(["a"])
        let one = await system.handOver()
        XCTAssertEqual(one, .init(all: 1, late: 0))
        await system.stop("a", drop: true)
    }

    /// A server that can't continue: the core says no, and it isn't counted as the system's any more.
    func testWhatTheCoreKeepsIsPrisms() async throws {
        let core = FakeCore(offered: [handoff("a")])
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        core.state.withLock { $0.keeps = true }
        XCTAssertTrue(system.takes("a"))
        await system.handOver()
        XCTAssertTrue(system.takes("a"), "once can be only for now: its size wasn't known yet")
        await system.handOver()
        XCTAssertFalse(system.takes("a"))
        core.state.withLock { $0.keeps = false }
        let taken = await system.handOver()
        XCTAssertEqual(taken.all, 1)
        XCTAssertTrue(system.takes("a"), "now it can")
        await system.stop("a", drop: true)
    }

    /// Prism leaves the screen in the middle, or a task comes and the rest stays.
    func testEachFileCountsInItsOwnMoment() async throws {
        let core = FakeCore(offered: [handoff("c"), handoff("b"), handoff("a")])
        core.state.withLock { $0.slow = ["a": .milliseconds(100), "b": .milliseconds(700), "c": .milliseconds(1400)] }
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        let going = Locked(true)
        let leaving = Task { await system.handOver { going.withLock { $0 } } }
        try await Task.sleep(for: .milliseconds(400))
        system.behind(true)
        try await Task.sleep(for: .milliseconds(650))
        going.withLock { $0 = false }
        let taken = await leaving.value
        XCTAssertEqual(taken, .init(all: 2, late: 1))
        XCTAssertFalse(system.has("c"))
        XCTAssertEqual(core.log, ["given a", "given b", "given c", "finish c"], "all are stopped at once, and what comes too late goes on in Prism")
        for id in ["a", "b"] { await system.stop(id, drop: true) }
    }

    /// "Open Prism and it goes on at once": what the system got late comes back whatever Settings say.
    func testLateOnesComeBack() async throws {
        for way in ["always through the system", "automatic"] {
            let core = FakeCore(offered: [handoff("a")])
            let system = SystemDownloads()
            await system.connect(core, progress: { _, _ in }, trouble: { _ in })
            system.behind(true)
            let taken = await system.handOver()
            XCTAssertEqual(taken, .init(all: 1, late: 1))
            system.behind(false)
            if way == "automatic" { await system.takeBack() } else { await system.catchUp() }
            XCTAssertFalse(system.has("a"), way)
            XCTAssertEqual(core.log, ["given a", "finish a"], way)
        }
    }

    /// "Only on Wi-Fi" is meant also for what the system has already.
    func testStricterSettingsTakeItBack() async throws {
        let core = FakeCore(offered: [handoff("a")])
        let system = SystemDownloads()
        await system.connect(core, progress: { _, _ in }, trouble: { _ in })
        await system.handOver()
        await system.letGo { $0.metered }
        XCTAssertFalse(system.has("a"))
        XCTAssertEqual(core.log, ["given a", "finish a"])
    }
}

@MainActor
final class EventPipeTests: XCTestCase {
    private var heard: [String] = []

    private func hear(_ events: [Event], _: [PrismCore.Progress]) {
        for case .queueFinished(let name) in events { heard.append(name) }
    }

    /// While the list is read anew, news waits: applied before, the older list would take it back.
    func testNewsWaitsForTheList() async throws {
        let pipe = EventPipe()
        pipe.connect { [weak self] in self?.hear($0, $1) }
        pipe.onEvent(event: .queueFinished(name: "1"))
        pipe.hold()
        pipe.onEvent(event: .queueFinished(name: "2"))
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(heard, [])
        pipe.connect { [weak self] in self?.hear($0, $1) }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(heard, ["1", "2"])
    }

    /// What the app does about an event it does at once, with the store already up to date.
    func testTheAppHearsAtOnce() {
        let store = PrismStore.showing(items: [Sample.item("a", "a", status: .downloading)])
        var seen: [Status?] = []
        store.heard = { _ in seen.append(store.item("a")?.status) }
        store.hear([.itemsChanged(items: [Sample.item("a", "a", status: .completed)])])
        XCTAssertEqual(seen, [.completed])
    }

    func testAReloadLosesNoNews() async throws {
        let core = FakeCore()
        let old = Sample.item("a", "a", status: .downloading)
        core.state.withLock { $0.lists = [[old]] }
        let store = PrismStore.showing(items: [old], core: core)
        store.hear([.reload])
        try await Task.sleep(for: .milliseconds(100))
        // The list is read already, but it isn't here yet.
        store.pipe.onEvent(event: .itemsChanged(items: [Sample.item("a", "a", status: .completed)]))
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(store.item("a")?.status, .downloading, "it waits for the list")
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(store.item("a")?.status, .completed)
    }
}

@MainActor
final class MonitorsTests: XCTestCase {
    /// Until the system has said how the phone is connected, nobody may tell the core it is on
    /// Wi-Fi: it would begin what waits for one.
    func testAnUnknownConnectionIsntToldAsWifi() async throws {
        let core = FakeCore()
        Monitors(store: .showing(items: [], core: core)).tell()
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(core.log, ["power"])
    }
}
