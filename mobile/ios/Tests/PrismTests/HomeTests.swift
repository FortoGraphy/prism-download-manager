import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

/// What stands where on the Downloads screen and in the list of all downloads.
@MainActor
final class HomeTests: XCTestCase {
    private func item(_ id: String, _ status: Status, _ change: (inout Item) -> Void = { _ in }) -> Item {
        var i = Sample.item(id, id + ".zip", status: status)
        i.trashed = false
        i.hold = nil
        change(&i)
        return i
    }

    /// Every download is in exactly one part, and none of the trash is.
    func testEveryDownloadHasItsPlace() {
        let all = [
            item("runs", .downloading), item("system", .queued) { $0.hold = .system }, item("failed", .failed), item("wifi", .queued) { $0.hold = .wifi },
            item("offline", .downloading) { $0.hold = .offline }, item("queued", .queued), item("paused", .paused), item("done", .completed), item("gone", .failed) { $0.trashed = true },
        ]
        let parts = HomeParts(all)
        XCTAssertEqual(Set(parts.needs.map(\.id)), ["failed", "wifi"], "only what the user can solve")
        XCTAssertEqual(parts.recent.map(\.id), ["done"])
        XCTAssertTrue(parts.waiting.map(\.id).contains("paused"))
        XCTAssertTrue(parts.waiting.map(\.id).contains("queued"))
        XCTAssertEqual(parts.rows.count, 8)
        XCTAssertEqual(Set(parts.rows.map(\.id)).count, 8)
    }

    /// What the prism shows isn't in the list for the second time.
    func testBeamsAreNotRows() {
        let parts = HomeParts([item("a", .downloading), item("b", .downloading)], beams: ["a"])
        XCTAssertEqual(parts.running.map(\.id), ["b"])
    }

    func testTheLastFiveAreShown() {
        let all = (0..<9).map { n in item("\(n)", .completed) { $0.finishedAt = Int64(n) } }
        XCTAssertEqual(HomeParts(all).recent.map(\.id), ["8", "7", "6", "5", "4"])
    }

    /// A long part ends with the way to all of it, so what is under it stays in sight.
    func testALongPartIsCut() {
        let bad = (0..<4).map { item("f\($0)", .failed) }
        XCTAssertEqual(HomeParts(bad).needs.count, 4)
        XCTAssertNil(HomeParts(bad).whole[.needs])
        let more = HomeParts(bad + [item("f4", .failed)])
        XCTAssertEqual(more.needs.count, 3)
        XCTAssertEqual(more.whole[.needs], 5)
        let queue = HomeParts((0..<30).map { n in item("q\(n)", .queued) { $0.position = Int64(n) } })
        XCTAssertEqual(queue.waiting.map(\.id), ["q0", "q1", "q2"])
        XCTAssertEqual(queue.whole[.waiting], 30)
    }

    /// One row for all that wait for Wi-Fi, counted among the others.
    func testWhatWaitsForWifiIsOneRow() {
        let two = (0..<2).map { item("w\($0)", .queued) { $0.hold = .wifi } }
        XCTAssertEqual(HomeParts([two[0]]).needs.map(\.id), ["w0"], "one alone has its own row")
        let parts = HomeParts(two + (0..<3).map { item("f\($0)", .failed) })
        XCTAssertEqual(parts.wifi.count, 2)
        XCTAssertEqual(parts.needs.count, 3)
        let full = HomeParts(two + (0..<4).map { item("f\($0)", .failed) })
        XCTAssertEqual(full.needs.count, 2)
        XCTAssertEqual(full.whole[.needs], 6)
    }

    /// An archive that wants its password is done but needs the user.
    func testAPasswordIsAQuestion() {
        let i = item("a", .completed) { $0.archive = Archive(state: .needsPassword, folder: nil, problem: nil, skipped: 0, deleted: false) }
        XCTAssertTrue(i.needsUser)
        XCTAssertEqual(HomeParts([i]).needs.map(\.id), ["a"])
    }

    func testWhatWaitsStandsInItsOrder() {
        let all = [
            item("stopped", .paused) { $0.addedAt = 99 }, item("second", .queued) { $0.position = 2 }, item("first", .queued) { $0.position = 1 },
        ]
        XCTAssertEqual(HomeParts(all).waiting.map(\.id), ["first", "second", "stopped"])
    }

    /// The heading says what really is in the part, also when only a few of them are in sight.
    func testTheHeadingSaysWhatWaits() {
        let queued = (0..<5).map { n in item("q\(n)", .queued) { $0.position = Int64(n) } }, paused = (0..<5).map { item("p\($0)", .paused) }
        XCTAssertEqual(HomeParts(queued).heading, .queued)
        XCTAssertEqual(HomeParts(paused).heading, .paused)
        let both = HomeParts(queued + paused)
        XCTAssertEqual(both.heading, .both)
        XCTAssertEqual(both.waiting.map(\.id), ["q0", "q1", "q2"], "the paused ones are out of sight")
        XCTAssertEqual(HomeParts([item("net", .paused) { $0.hold = .offline }]).heading, .queued, "it goes on by itself")
        // "All 10" beside the heading leads to a filter that has them all.
        XCTAssertEqual(ListCounts(queued + paused)[.waiting], 10)
    }

    /// Links added at once have one time; their places keep the order in which the user gave them, and the
    /// core hands them over in any order after a start.
    func testABatchKeepsItsOrder() {
        let given = (0..<6).map { n in item("x\((n * 5 + 3) % 7)", .downloading) { $0.addedAt = 1000; $0.position = Int64(n + 1) } }
        let ids = given.map(\.id)
        for all in [given, given.reversed(), given.sorted { $0.id < $1.id }] {
            XCTAssertEqual(HomeParts(Array(all.filter { $0.position <= 4 })).running.map(\.id), Array(ids.prefix(4)))
            var lens = ListLens()
            XCTAssertEqual(lens.shown(all).map(\.id), ids.reversed(), "the newest first")
            lens.sort(by: .added)
            XCTAssertEqual(lens.shown(all).map(\.id), ids)
            XCTAssertEqual(PrismStore.showing(items: all).beams.map(\.id), Array(ids.prefix(4)))
        }
    }

    // ----- the list of all

    /// What is done first comes first; what nobody knows stands at the end whichever way the list is turned.
    func testTimeLeftBeginsWithTheShortest() {
        let all = [item("long", .downloading), item("done", .completed), item("short", .downloading), item("unknown", .downloading)]
        func now(_ eta: UInt64?, _ speed: UInt64) -> PrismCore.Progress {
            PrismCore.Progress(id: "", status: .downloading, downloaded: 1, size: nil, speed: speed, etaSecs: eta, connections: 1, detail: nil, fraction: nil)
        }
        let progress = ["long": now(900, 5), "short": now(3, 1), "unknown": now(nil, 0)]
        var lens = ListLens()
        lens.sort(by: .eta)
        XCTAssertEqual(lens.shown(all, progress: progress).prefix(2).map(\.id), ["short", "long"])
        lens.sort(by: .eta)
        XCTAssertEqual(lens.shown(all, progress: progress).prefix(2).map(\.id), ["long", "short"])
        lens.sort(by: .speed)
        XCTAssertEqual(lens.shown(all, progress: progress).prefix(2).map(\.id), ["long", "short"])
        lens.sort(by: .speed)
        XCTAssertEqual(lens.shown(all, progress: progress).prefix(2).map(\.id), ["short", "long"])
    }

    func testSizeIsOneOrderOverAll() {
        let all = [item("done", .completed) { $0.size = 20 }, item("none", .queued) { $0.size = nil }, item("big", .paused) { $0.size = 30 }, item("small", .completed) { $0.size = 10 }]
        var lens = ListLens()
        lens.sort(by: .size)
        XCTAssertEqual(lens.shown(all).map(\.id), ["big", "done", "small", "none"])
        lens.sort(by: .size)
        XCTAssertEqual(lens.shown(all).map(\.id), ["small", "done", "big", "none"])
    }

    /// The four above the list don't overlap: every download is in one of them besides "All".
    func testTheMainFiltersDoNotOverlap() {
        for i in [item("a", .downloading), item("b", .paused), item("c", .failed), item("d", .completed), item("e", .completed) { $0.trashed = true }] {
            XCTAssertEqual(ListFilter.main.dropFirst().filter { $0.takes(i, missing: []) }.count, 1, i.id)
        }
        XCTAssertEqual(Set(ListFilter.main + ListFilter.more), Set(ListFilter.allCases))
    }

    func testTheTrashIsOfferedWhenThereIsSomething() {
        let one = item("a", .completed)
        XCTAssertEqual(ListCounts([one], missing: []).offered(.all), [.all, .unfinished, .completed])
        let thrown = item("b", .completed) { $0.trashed = true }
        XCTAssertEqual(ListCounts([one, thrown], missing: []).offered(.all), [.all, .unfinished, .completed, .trash])
        XCTAssertEqual(ListCounts([one], missing: []).offered(.trash).last, .trash, "the one in use stays")
    }

    func testKindAndQueueNarrow() {
        let all = [item("film", .completed) { $0.tint = "type-video" }, item("song", .queued) { $0.tint = "type-audio"; $0.queueId = "night" }]
        var lens = ListLens()
        lens.kind = "type-video"
        XCTAssertTrue(lens.isNarrow)
        XCTAssertEqual(lens.shown(all, missing: [], progress: [:]).map(\.id), ["film"])
        lens.widen()
        XCTAssertFalse(lens.isNarrow)
        lens.queue = "night"
        XCTAssertEqual(lens.shown(all, missing: [], progress: [:]).map(\.id), ["song"])
    }

    func testAllDownloadsBeginAsSettingsSay() {
        let home = Home(keeps: false), nav = Navigation()
        nav.go(.downloads)
        home.first = .unfinished
        home.openAll(nav)
        XCTAssertEqual(home.lens.filter, .unfinished)
        XCTAssertEqual(nav.paths[.downloads], [.downloads(search: false)])
        // Searching looks everywhere.
        nav.paths[.downloads] = []
        home.openAll(nav, search: true)
        XCTAssertEqual(home.lens.filter, .all)
    }

    /// From the list of all downloads a detail leads back to it.
    func testTheDetailKeepsTheList() {
        let nav = Navigation()
        nav.go(.downloads)
        nav.push(.downloads(search: false))
        nav.show(item: "a")
        XCTAssertEqual(nav.paths[.downloads], [.downloads(search: false)])
    }

    // ----- the line under a name

    func testTheLineLosesTheAmountFirst() {
        let p = Pieces(percent: "84 %", amount: "10 z 12 MB", state: nil, speed: "1,6 MB/s", left: "40 s")
        XCTAssertEqual(p.lines, ["84 % · 10 z 12 MB · 1,6 MB/s · 40 s", "84 % · 1,6 MB/s · 40 s", "84 % · 1,6 MB/s"])
        XCTAssertEqual(Pieces(percent: nil, amount: nil, state: "Finding out", speed: nil, left: nil).lines, ["Finding out"])
    }

    /// While a file is put together neither its first nor its last per cent says anything.
    func testNoWholePercentWhileFinishing() {
        let i = item("v", .processing)
        func at(_ part: Double) -> Double? {
            i.fraction(PrismCore.Progress(id: "v", status: .processing, downloaded: 9, size: 9, speed: 0, etaSecs: nil, connections: 0, detail: nil, fraction: part))
        }
        XCTAssertNil(at(0))
        XCTAssertNil(at(1))
        XCTAssertEqual(at(0.5), 0.5)
    }
}
