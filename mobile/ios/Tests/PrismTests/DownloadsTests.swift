import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

/// What the home screen and the sheets of Add decide by themselves.
@MainActor
final class DownloadsTests: XCTestCase {
    /// A long list comes by sixty; one that is wanted far down is among them at once.
    func testALongListComesInParts() {
        let all = Array(0..<1000)
        var reel = Reel()
        XCTAssertEqual(reel.cut(all).count, 60)
        XCTAssertTrue(reel.isCut(61))
        XCTAssertFalse(reel.isCut(60))
        reel.more()
        XCTAssertEqual(reel.cut(all).last, 119)
        reel.reach(500)
        XCTAssertEqual(reel.cut(all).count, 530)
        reel.reach(3)
        XCTAssertEqual(reel.cut(all).count, 530, "it never gets shorter by that")
        reel.reach(999)
        XCTAssertEqual(reel.cut(all).count, 1000)
        XCTAssertFalse(reel.isCut(1000))
        reel.rewind()
        XCTAssertEqual(reel.cut(all).count, 60)
    }

    /// "Cancel" on what was just shared: a small file is often finished before the finger is there.
    func testCancelLeavesAFinishedFile() {
        let coming = Sample.item("a", "a.zip", status: .downloading)
        let failed = Sample.item("b", "b.zip", status: .failed)
        let done = Sample.item("c", "c.zip", status: .completed)
        XCTAssertEqual(Actions.coming([coming, failed, done]).map(\.id), ["a", "b"])
        XCTAssertTrue(Actions.coming([done]).isEmpty)
    }

    /// Another quality: only the question about the same page answers it, and only once.
    func testTheWaitingVideoIsTakenOnce() {
        let q = NewQuality()
        q.wait("https://example.com/v", "a")
        XCTAssertNil(q.take("https://example.com/other"))
        XCTAssertEqual(q.take("https://example.com/v"), "a")
        XCTAssertNil(q.take("https://example.com/v"))
        // One that has failed is replaced too, but it doesn't start again when nothing is picked.
        q.wait("https://example.com/v", "b", runs: false)
        XCTAssertEqual(q.waits("https://example.com/v"), "b")
        XCTAssertNil(q.take("https://example.com/v"))
        XCTAssertNil(q.waits("https://example.com/v"))
    }

    /// All bytes are here and the video is being put together: "100 %" would say it is done.
    func testPuttingTogetherHasNoPercent() {
        let i = Sample.item("v", "film.mp4", status: .processing)
        func now(_ status: Status, _ part: Double?) -> PrismCore.Progress {
            PrismCore.Progress(id: "v", status: status, downloaded: 1000, size: 1000, speed: 0, etaSecs: nil, connections: 0, detail: nil, fraction: part)
        }
        XCTAssertNil(i.fraction(now(.processing, nil)))
        XCTAssertEqual(i.fraction(now(.processing, 0.4)), 0.4, "making an MP4 knows how far it is")
        XCTAssertEqual(i.fraction(now(.downloading, nil)), 1)
    }

    /// Pasting shows at once what the link leads to, typing doesn't ask servers that are half written.
    func testPastingIsKnownFromTyping() {
        let a = "https://www.youtube.com/watch?v=aqzBuDmL6O0", b = "https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        XCTAssertTrue(AddPanel.pasted("", a))
        XCTAssertTrue(AddPanel.pasted(a, b), "another link of the same length")
        XCTAssertFalse(AddPanel.pasted("https://e.co", "https://e.com"))
        XCTAssertFalse(AddPanel.pasted("https://e.com", "https://e.co"))
        XCTAssertFalse(AddPanel.pasted(a, a + "&"))
        XCTAssertFalse(AddPanel.pasted("aaaa", "aaaaa"))
    }

    func testThePatternShowsWhatItMakes() {
        XCTAssertEqual(PatternForm.examples("https://e.com/i[01-20].jpg"), ["https://e.com/i01.jpg", "https://e.com/i02.jpg", "…", "https://e.com/i20.jpg"])
        XCTAssertEqual(PatternForm.examples("https://e.com/i[9-10].jpg"), ["https://e.com/i9.jpg", "https://e.com/i10.jpg"])
        XCTAssertTrue(PatternForm.examples("https://e.com/i[5-2].jpg").isEmpty)
        XCTAssertTrue(PatternForm.examples("https://e.com/i.jpg").isEmpty)
    }

    func testArchivesAreKnownByName() {
        for name in ["a.zip", "a.tar.gz", "a.7z.001", "a.r00", "A.RAR"] { XCTAssertTrue(FileForm.archive(name), name) }
        for name in ["a.pdf", "zip", "a.gz.txt"] { XCTAssertFalse(FileForm.archive(name), name) }
    }

    func testPickingWithAFinger() {
        let home = Home(keeps: false)
        let order = ["a", "b", "c", "d"]
        // Rows of 60 points from 300 on.
        let row = { (y: CGFloat) in order.indices.contains(Int((y - 300) / 60)) ? order[Int((y - 300) / 60)] : nil }
        home.hold("b", among: order)
        home.sweep(from: 390, to: 390, row: row)
        home.sweep(from: 390, to: 510, row: row)
        XCTAssertEqual(home.picked, ["b", "c", "d"])
        home.sweep(from: 390, to: 450, row: row)
        XCTAssertEqual(home.picked, ["b", "c"], "going back lets go again")
        home.sweep(from: 390, to: 385, row: row)
        XCTAssertEqual(home.picked, ["b"])
        home.sweep(from: 390, to: 450, row: row)
        home.lifted()
        home.forget(notIn: [Sample.item("b", "b")])
        XCTAssertEqual(home.picked, ["b"])
    }

    /// A finger that only holds picks one row, also when the list has moved under it: "Delete" once
    /// took four downloads where one was meant.
    func testHoldingPicksOne() {
        let home = Home(keeps: false)
        let order = ["a", "b", "c", "d"]
        var up: CGFloat = 300
        let row = { (y: CGFloat) in order.indices.contains(Int((y - up) / 60)) ? order[Int((y - up) / 60)] : nil }
        home.hold("a", among: order)
        home.sweep(from: 330, to: 330, row: row)
        up = 150
        for y in [330, 334, 326, 321, 330] as [CGFloat] { home.sweep(from: 330, to: y, row: row) }
        XCTAssertEqual(home.picked, ["a"])
        // Meanwhile nothing in the list changes its place, whatever comes and goes.
        XCTAssertEqual(home.held, order)
        XCTAssertFalse(home.laid)
        // The same finger: the button of the row hears it go up too.
        home.toggle("a")
        XCTAssertEqual(home.picked, ["a"])
        home.lifted()
        XCTAssertNil(home.held)
        XCTAssertTrue(home.laid)
        home.toggle("a")
        XCTAssertEqual(home.picked, ["a"], "the finger was only lifted")
        // Holding another one adds it; the rows are as they should be already.
        home.hold("c", among: order)
        XCTAssertTrue(home.laid)
        home.stop()
        XCTAssertNil(home.held)
        XCTAssertFalse(home.sweeping)
    }

    /// The list was still gliding and the gesture gave up: the finger that stayed picks the row, it never
    /// opens it. After a hold that was seen the same finger does nothing more.
    func testAFingerThatStayedPicks() {
        let home = Home(keeps: false)
        home.stayed(on: "b", among: ["a", "b"])
        XCTAssertEqual(home.picked, ["b"])
        XCTAssertTrue(home.laid)
        XCTAssertNil(home.held)
        home.stop()
        home.hold("a", among: ["a", "b"])
        home.stayed(on: "b", among: ["a", "b"])
        home.lifted()
        home.stayed(on: "b", among: ["a", "b"])
        XCTAssertEqual(home.picked, ["a"])
    }

    /// Held for 0.4 s and more, whenever the app comes to it. The last finger says nothing about a tap
    /// that came without one.
    func testWhatIsHolding() {
        XCTAssertFalse(Finger.Stay(down: 10, up: 10.2, heard: 510).held(now: 510.7))
        XCTAssertTrue(Finger.Stay(down: 10, up: 10.6, heard: 510).held(now: 510))
        XCTAssertFalse(Finger.Stay(down: 10, up: 10.6, heard: 510).held(now: 513))
        XCTAssertTrue(Finger.Stay(down: 10, up: nil, heard: 510).held(now: 510.5))
        XCTAssertFalse(Finger.Stay(down: 10, up: nil, heard: 510).held(now: 510.1))
    }

    /// Of a file's name everything before its ending is picked first.
    func testTheEndingOfANameStays() {
        for (name, stem) in [("louka.mp4", 5), ("a.tar.gz", 5), ("Kapitola 1. Uvod do deje", 24), ("bez", 3), ("letní \u{1F33B}.jpg", 8)] { XCTAssertEqual(Field.stem(name), stem, name) }
    }

    /// Two downloads after each other: the slip shows the newer one, whatever the core still says
    /// about the older one.
    func testTheSlipShowsTheNewestDownload() async throws {
        let slip = Slip()
        let a = Sample.item("a", "a.zip", status: .downloading), b = Sample.item("b", "b.zip", status: .downloading)
        slip.started([a])
        XCTAssertEqual(slip.now, .started(["a"], shared: false))
        try await Task.sleep(for: .milliseconds(1700))
        slip.started([b])
        XCTAssertEqual(slip.now, .started(["b"], shared: false))
        slip.started([a], shared: true)
        XCTAssertEqual(slip.now, .started(["b"], shared: false), "the older one is told a second time")
        slip.finished(Sample.item("a", "a.zip", status: .completed))
        XCTAssertEqual(slip.now, .started(["b"], shared: false), "its end waits")
        slip.finished(Sample.item("b", "b.zip", status: .completed))
        XCTAssertEqual(slip.now, .done("b"))
        XCTAssertEqual(slip.arrivals, 2)
        slip.close()
        XCTAssertNil(slip.now)
    }

    /// Its four and a half seconds are seconds of the clock, also when the main thread is busy the whole time.
    func testTheSlipGoesAwayInTimeOnABusyPhone() async throws {
        let slip = Slip()
        slip.started([Sample.item("a", "a.zip", status: .downloading)])
        let busy = Task { while !Task.isCancelled { usleep(500_000); await Task.yield() } }
        let began = ContinuousClock.now
        while slip.now != nil, ContinuousClock.now - began < .seconds(12) { await Task.yield() }
        busy.cancel()
        XCTAssertNil(slip.now)
        XCTAssertGreaterThan(ContinuousClock.now - began, .seconds(4))
        XCTAssertLessThan(ContinuousClock.now - began, .seconds(7.5))
    }

    /// The links of one tap come one by one and are one slip.
    func testLinksOfOneTapAreOneSlip() {
        let slip = Slip()
        for id in ["a", "b", "c"] { slip.started([Sample.item(id, id, status: .downloading)]) }
        XCTAssertEqual(slip.now, .started(["a", "b", "c"], shared: false))
        slip.finished(Sample.item("a", "a", status: .completed))
        XCTAssertEqual(slip.now, .started(["a", "b", "c"], shared: false))
        slip.close()
    }

    /// A small file is here before the slip of its batch: that slip says it, and it doesn't come once
    /// more on its own a minute later.
    func testWhatABatchSaidIsNotSaidAgain() {
        let slip = Slip()
        let ids = ["a", "b"]
        let look = slip.look("page", url: "https://e.com")
        slip.finished(Sample.item("a", "a", status: .completed))
        slip.finished(Sample.item("x", "x", status: .completed))
        slip.started(ids.map { Sample.item($0, $0, status: .downloading) })
        XCTAssertEqual(slip.now, .started(ids, shared: false))
        slip.over(look, url: "https://e.com")
        let other = slip.look("other", url: "https://f.com")
        slip.over(other, url: "https://f.com")
        XCTAssertEqual(slip.now, .done("x"), "only what the batch didn't have")
        slip.close()
    }

    /// What ended meanwhile is said when the question about the new link is answered.
    func testAnEndWaitsForTheAnswer() {
        let slip = Slip()
        let look = slip.look("page", url: "https://e.com")
        slip.finished(Sample.item("a", "a.zip", status: .completed))
        guard case .looking = slip.now else { return XCTFail("the new one isn't shown") }
        slip.over(look, url: "https://e.com")
        XCTAssertEqual(slip.now, .done("a"))
        slip.close()
    }

    /// A download ends while a sheet is open; when that one closes, what was begun in it is said first.
    func testAnEndUnderASheetWaits() async throws {
        let slip = Slip()
        slip.covered(true)
        slip.finished(Sample.item("a", "a.zip", status: .completed))
        XCTAssertFalse(slip.speaks)
        slip.covered(false)
        XCTAssertFalse(slip.speaks, "the sheet is just going")
        slip.started([Sample.item("b", "b.zip", status: .downloading)])
        XCTAssertTrue(slip.speaks, "a new one is said at once")
        slip.close()
        slip.finished(Sample.item("c", "c.zip", status: .completed))
        // A busy computer can need longer than the 0.7 s.
        for _ in 0..<50 where !slip.speaks { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertTrue(slip.speaks)
        slip.close()
    }

    /// One sheet goes and another comes at once: what ended still waits.
    func testAnEndWaitsUnderTheNextSheetToo() async throws {
        let slip = Slip()
        slip.covered(true)
        slip.finished(Sample.item("a", "a.zip", status: .completed))
        slip.covered(false)
        slip.covered(true)
        let clock = ContinuousClock(), begun = clock.now
        while clock.now - begun < .seconds(1) { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertFalse(slip.speaks)
        slip.close()
    }

    /// One thing stands over the bar: a message, then the slip, then the page's offer, then the player.
    func testOneThingOverTheBar() {
        XCTAssertEqual(OverBar.turn(picking: true, message: true, slip: true), .picking)
        XCTAssertEqual(OverBar.turn(picking: false, message: true, slip: true), .message)
        XCTAssertEqual(OverBar.turn(picking: false, message: false, slip: true), .slip)
        XCTAssertEqual(OverBar.turn(picking: false, message: false, slip: false), .player)
    }

    /// A button never promises what the screen can't do.
    func testOnlyRepairsTheScreenCanDo() {
        XCTAssertEqual(ProblemState.way(.networkSettings, []), .retry)
        XCTAssertEqual(ProblemState.way(.none, []), .retry)
        XCTAssertEqual(ProblemState.way(.openBrowser, [.openBrowser, .signIn]), .openBrowser)
        XCTAssertEqual(ProblemState.way(.chooseFolder, [.openBrowser, .signIn]), .retry)
    }

    /// "Wi-Fi only" of one download is on also when only Settings keep it there, and it says who does.
    func testTheSwitchForWifiFollowsSettings() {
        var i = Sample.item("a", "a.torrent", kind: .torrent, status: .queued, hold: .wifi)
        XCTAssertFalse(i.keptToWifi)
        XCTAssertEqual(i.wifiNote(all: false), t("It waits when you are on mobile data."))
        i.wifiBySettings = true
        XCTAssertTrue(i.keptToWifi)
        XCTAssertEqual(i.wifiNote(all: false), t("On for all torrents in Settings › Mobile data & battery."))
        XCTAssertEqual(i.wifiNote(all: true), t("On for all downloads in Settings › Mobile data & battery."))
        (i.wifiOnly, i.wifiBySettings) = (true, false)
        XCTAssertTrue(i.keptToWifi)
        XCTAssertEqual(i.wifiNote(all: false), t("It waits when you are on mobile data."))
        XCTAssertFalse(Sample.idle.onlyWifi)
    }

    /// Trying again doesn't repair a proxy; its settings are inside Prism.
    func testAProxyErrorLeadsToItsSettings() async throws {
        let key = "Prism can't connect through your proxy. Check its address, name and password in Settings › Connection & proxy."
        let bad = Sample.item("a", "a.zip", status: .failed, error: CoreText(key: key, args: [:], count: nil), fix: .retry)
        XCTAssertEqual(bad.help?.title, t("Open settings"))
        XCTAssertNil(Sample.item("b", "b.zip", status: .failed, fix: .retry).help)
        let nav = Navigation(keeps: false)
        await AppModel.shared.actions.repair(bad, nav: nav) { _, _ in XCTFail("no sheet") }
        XCTAssertEqual(nav.tab, .settings)
        XCTAssertEqual(nav.paths[.settings], [.settings("connection")])
    }

    /// Before the first byte nothing is "processing", whatever the tools for videos call it.
    func testWhatIsSaidBeforeADownloadBegins() {
        func progress(_ status: Status, _ bytes: UInt64) -> PrismCore.Progress {
            PrismCore.Progress(id: "v", status: status, downloaded: bytes, size: nil, speed: 0, etaSecs: nil, connections: 0, detail: nil, fraction: nil)
        }
        var video = Sample.item("v", "film.mp4", status: .processing)
        video.kind = .video
        video.downloaded = 0
        XCTAssertEqual(video.asked(progress(.processing, 0)), t("Finding the video…"))
        XCTAssertNil(video.asked(progress(.downloading, 0)))
        XCTAssertNil(video.asked(progress(.processing, 4096)), "being put together")
        video.kind = .http
        video.size = nil
        XCTAssertEqual(video.asked(progress(.connecting, 0)), t("Finding out what it is…"))
        video.status = .completed
        XCTAssertNil(video.asked(nil))
    }

    func testShowClearsWhatWouldHideIt() {
        let home = Home(keeps: false)
        home.lens.filter = .completed
        home.lens.category = "video"
        home.lens.kind = "type-video"
        home.lens.search = "a"
        home.start(picking: "a")
        home.reveal("b")
        XCTAssertEqual(home.wanted, "b")
        XCTAssertEqual(home.lens.filter, .all)
        XCTAssertNil(home.lens.category)
        XCTAssertNil(home.lens.kind)
        XCTAssertEqual(home.lens.search, "")
        XCTAssertFalse(home.picking)
    }

    /// "Change quality": the core puts the new one in the place of the old one by itself. When the app
    /// did it in two steps, an error of the first left nothing.
    func testAnotherQualityTakesThePlaceOfTheOldOne() throws {
        let page = "https://video.example/one"
        NewQuality.shared.wait(page, "old")
        guard case .video(let again) = AskPanel.form(.video(pageUrl: page)) else { return XCTFail("not a video") }
        XCTAssertEqual(try again.answer(.now).replaces, "old")
        guard case .video(let other) = AskPanel.form(.video(pageUrl: "https://video.example/two")) else { return XCTFail("not a video") }
        XCTAssertNil(try other.answer(.now).replaces)
        XCTAssertEqual(NewQuality.shared.take(page), "old")
        guard case .video(let later) = AskPanel.form(.video(pageUrl: page)) else { return XCTFail("not a video") }
        XCTAssertNil(try later.answer(.now).replaces, "only once")
    }

    func testPlayingFilesHaveAPlaySign() {
        XCTAssertEqual(Sample.item("a", "a.mp4", status: .completed, tint: "type-video").openIcon, "play")
        XCTAssertEqual(Sample.item("b", "b.zip", status: .completed, tint: "type-archive").openIcon, "open-file")
    }

    // ----- writing a link

    /// "Go" on the keyboard of a long link writes a new line where the cursor stands. It is the end of
    /// the writing; lines that were pasted are links.
    func testTheKeyAtTheEndOfTheKeyboard() {
        let a = "https://example.com/a.zip"
        XCTAssertTrue(Field.ended(a, a + "\n"))
        XCTAssertTrue(Field.ended(a, "https://exam\nple.com/a.zip"), "the cursor stood inside")
        XCTAssertTrue(Field.ended(a, "\n" + a))
        XCTAssertTrue(Field.ended("a\nb", "a\n\nb"))
        XCTAssertTrue(Field.ended("", "\n"))
        XCTAssertFalse(Field.ended(a, a))
        XCTAssertFalse(Field.ended(a, a + "x"))
        XCTAssertFalse(Field.ended(a, a + "\n" + a), "two links pasted")
        XCTAssertFalse(Field.ended("", a + "\n"), "copied with the end of its line")
        XCTAssertFalse(Field.ended(a + "\n", a), "the line deleted again")
    }

    // ----- rows that move

    /// "Pause" takes a row from the prism into the list; the second tap of a double tap would pick the
    /// filter that comes under the finger.
    func testATapRightAfterTheRowsMoved() async throws {
        let home = Home(keeps: false)
        func order(_ beams: [String], _ rows: [String], open: Bool = false) -> Home.Order {
            Home.Order(lens: home.lens, open: [open], beams: beams, rows: rows)
        }
        let old = order(["a"], ["b", "c"])
        XCTAssertTrue(order([], ["a", "b", "c"]).moved(from: old), "the same ones in the same order, but the prism is empty")
        XCTAssertTrue(order(["a"], ["c"]).moved(from: old))
        XCTAssertFalse(order(["a"], ["b", "c"]).moved(from: old))
        XCTAssertFalse(old.moved(from: order([], [])), "the list has only come")
        XCTAssertFalse(order(["a"], ["c"], open: true).moved(from: old), "the user has opened the search")
        var other = order(["a"], ["c"])
        other.lens.filter = .completed
        XCTAssertFalse(other.moved(from: old), "the user has picked a filter")

        home.moved()
        XCTAssertTrue(home.moving)
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertFalse(home.moving)
        home.moved()
        XCTAssertFalse(home.moving, "where files finish one after another the list still answers")
    }

    // ----- the server is gone

    /// "Next try in 12 s" beside 171 KB/s and "15 min": nothing comes, so there is neither.
    func testWaitingForTheNextTryHasNoPace() {
        let going = Sample.item("a", "a.zip"), stuck = Sample.item("b", "b.zip", status: .retrying)
        var p = Sample.progress(stuck, 0.5, speed: 171_000)
        p.detail = CoreText(key: "Next try in {time}", args: [:], count: nil)
        let store = PrismStore.showing(items: [going, stuck])
        func pace(_ speed: UInt64, _ eta: UInt64?) -> Activity {
            var a = Activity.none
            (a.downloading, a.speed, a.done, a.total, a.etaSecs) = (2, speed, 100_000, 1_100_000, eta)
            return a
        }
        store.hear([.activity(activity: pace(271_000, 3))], [Sample.progress(going, 0.5, speed: 100_000), p])
        XCTAssertEqual(store.live("b").progress?.speed, 0)
        XCTAssertNil(store.live("b").progress?.etaSecs)
        XCTAssertNotNil(store.live("b").progress?.detail, "when it tries again stays")
        XCTAssertEqual(store.live("a").progress?.speed, 100_000)
        XCTAssertEqual(store.activity.speed, 100_000)
        XCTAssertEqual(store.activity.etaSecs, 10, "with the pace of what does come")

        // It comes again: its own pace, and no word about a next try.
        p.status = .downloading
        store.hear([.activity(activity: pace(271_000, 3))], [p])
        XCTAssertEqual(store.live("b").progress?.speed, 171_000)
        XCTAssertNil(store.live("b").progress?.detail)
        XCTAssertEqual(store.activity, pace(271_000, 3))
    }

    // ----- what is in a torrent

    /// Paths come from strangers: 32,000 folders in one another are no reason to fall, and no file
    /// may be missing among those that can be picked.
    func testADeepTorrentKeepsAllItsFiles() {
        func file(_ id: UInt32, _ path: String) -> FileTree.Entry { .init(id: id, path: path, size: 1, icon: "file", tint: "type-other") }
        let deep = String(repeating: "a/", count: 32_000)
        let tree = FileTree([file(0, deep + "one.txt"), file(1, deep + "b/two.txt"), file(2, "top.txt"), file(3, String(repeating: "c/", count: 45) + "three.txt")])
        XCTAssertEqual(Set(tree.nodes.compactMap { $0.file?.id }), [0, 1, 2, 3])
        XCTAssertLessThanOrEqual(tree.nodes.map(\.depth).max() ?? 0, FileTree.deepest)
        XCTAssertEqual(FileTree.parts("Season 1/a.mkv"), ["Season 1", "a.mkv"])
        XCTAssertEqual((deep + "one.txt").short.count, 401)
        XCTAssertTrue((deep + "one.txt").short.hasSuffix("a/one.txt"))
        XCTAssertEqual("Season 1/a.mkv".short, "Season 1/a.mkv")
        let edge = Array(repeating: "d", count: FileTree.deepest) + ["e.txt"]
        XCTAssertEqual(FileTree.parts(edge.joined(separator: "/")), edge)
        XCTAssertEqual(FileTree.parts("d/" + edge.joined(separator: "/")).count, edge.count)
    }

    private func waits(_ next: Int64?, secs: String = "20", status: Status = .retrying, key: String = "Trying again in {secs} s") -> PrismCore.Progress {
        PrismCore.Progress(
            id: "a", status: status, downloaded: 0, size: nil, speed: 0, etaSecs: nil, connections: 0, detail: CoreText(key: key, args: ["secs": secs], count: nil), fraction: nil,
            nextTryAt: next
        )
    }

    /// The seconds until the next try go by here; what the clock can't say isn't said.
    func testTheNextTryIsCountedDown() {
        let now = Date(timeIntervalSince1970: 1_800_000_000), ms: Int64 = 1_800_000_000_000
        XCTAssertEqual(waits(ms + 20_000).wait(now), 20)
        XCTAssertEqual(waits(ms + 11_001).wait(now), 12)
        XCTAssertEqual(waits(ms + 1).wait(now), 1, "never below one")
        XCTAssertNil(waits(ms).wait(now), "it is being tried")
        XCTAssertNil(waits(ms - 3_600_000).wait(now))
        XCTAssertNil(waits(nil).wait(now))
        XCTAssertEqual(waits(ms + 3_600_000).wait(now), 20, "the clock was set back")
        XCTAssertNil(waits(ms + 20_000, status: .downloading).wait(now))
        var i = Sample.item("a", "a.zip", status: .retrying, done: 10 << 20)
        XCTAssertTrue(i.facts(waits(ms + 7_500), at: now).contains(t("Trying again in {secs} s", ["secs": 8])))
        XCTAssertTrue(i.facts(waits(ms - 1), at: now).contains(t("Retrying")))
        XCTAssertFalse(i.facts(waits(ms - 1), at: now).contains("20"))
        // The reason why it waits stays as it is.
        XCTAssertTrue(i.facts(waits(ms + 7_500, key: "The link has expired."), at: now).contains(t("The link has expired.")))
        // Who listens to the screen doesn't get a number that is old before it is said.
        XCTAssertTrue(i.spoken(waits(ms + 7_500)).contains(t("Retrying")))
        i.status = .paused
        XCTAssertFalse(i.facts(waits(ms + 7_500), at: now).contains("8"))
    }

    /// One clock for all of them, and none when nobody looks.
    func testTheSecondsStopWithTheLastOne() async throws {
        let tick = Tick()
        let a = Task { await tick.follow() }, b = Task { await tick.follow() }
        try? await Task.sleep(for: .milliseconds(1500))
        XCTAssertTrue(tick.runs)
        XCTAssertGreaterThan(tick.turn, 0)
        a.cancel()
        try? await Task.sleep(for: .milliseconds(200))
        XCTAssertTrue(tick.runs, "the other one still looks")
        b.cancel()
        try? await Task.sleep(for: .milliseconds(200))
        XCTAssertFalse(tick.runs)
        let last = tick.turn
        try? await Task.sleep(for: .milliseconds(1300))
        XCTAssertEqual(tick.turn, last)
    }

    /// A size in a sentence of the core is written like every other one.
    func testASizeInASentenceIsOurs() {
        let key = "There isn't enough space on the device: {size} more is needed."
        let bytes: UInt64 = 1_610_612_736
        XCTAssertTrue(t(CoreText(key: key, args: ["size": "9.9 GB", "sizeBytes": String(bytes)], count: nil)).contains(Format.bytes(bytes)))
        XCTAssertTrue(t(CoreText(key: key, args: ["size": "9.9 GB"], count: nil)).contains("9.9 GB"))
    }

    /// What is only a link yet has nothing to pause; everything else keeps its button.
    func testALinkThatWaitsCanOnlyGo() {
        var i = Sample.item("a", "Threads", status: .queued, size: nil, hold: .offline)
        XCTAssertEqual(i.mainAction, .pause)
        (i.path, i.position) = ("", .max)
        XCTAssertTrue(i.isLink)
        XCTAssertEqual(i.mainAction, .remove)
        (i.hold, i.status) = (nil, .connecting)
        XCTAssertEqual(i.mainAction, .pause)
        (i.hold, i.status) = (nil, .paused)
        XCTAssertEqual(i.mainAction, .start)
        (i.path, i.position) = ("/x/a.zip", 3)
        XCTAssertFalse(i.isLink)
    }

    /// What the rest of the list waits for says nothing about a link that isn't read yet.
    func testALinkKeepsWhatItWaitsFor() {
        var link = Sample.item("link", "Threads", status: .queued, size: nil, hold: .offline)
        (link.path, link.position) = ("", .max)
        let store = PrismStore.showing(items: [link, Sample.item("file", "a.zip", status: .queued, hold: .offline)])
        store.hear([.holdsChanged(holds: [:])])
        XCTAssertEqual(store.item("link")?.hold, .offline)
        XCTAssertNil(store.item("file")?.hold)
        link.hold = nil
        store.hear([.itemsChanged(items: [link])])
        XCTAssertNil(store.item("link")?.hold)
    }

    /// Where small files finish one after another, taps count most of the time.
    func testTheListAnswersBetweenItsMoves() async throws {
        let home = Home(keeps: false)
        home.moved()
        XCTAssertTrue(home.moving)
        for _ in 0..<200 where home.moving { try? await Task.sleep(for: .milliseconds(20)) }
        XCTAssertFalse(home.moving)
        home.moved()
        XCTAssertFalse(home.moving, "not again right after it")
        XCTAssertGreaterThan(Home.answers, Home.settles * 4)
    }
}
