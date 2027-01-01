import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

@MainActor
final class StoreTests: XCTestCase {
    func testBeamsKeepTheirColour() {
        let store = Sample.busy
        XCTAssertEqual(store.beams.map(\.ray), [0, 1, 2])
        XCTAssertEqual(store.beams.map(\.id), ["c", "b", "a"], "the one added first stands first")
        var done = Sample.running[0]
        done.status = .completed
        store.hear([.itemsChanged(items: [done])])
        // The others keep theirs; the free one goes to the next download.
        XCTAssertEqual(store.beams.first { $0.id == "b" }?.ray, 1)
        XCTAssertEqual(store.beams.first { $0.id == "c" }?.ray, 0)
    }

    func testProgressOfAnUnknownDownloadIsIgnored() {
        let store = Sample.empty
        store.hear([], [Sample.progress(Sample.running[0], 0.5, speed: 1)])
        XCTAssertTrue(store.items.isEmpty)
    }
}

/// How far a download is that the system has.
@MainActor
final class SystemProgressTests: XCTestCase {
    private var store = Sample.empty
    private var item = Sample.item("s", "a", status: .queued, hold: .system)

    private func core(_ downloaded: UInt64) {
        item.downloaded = downloaded
        store.hear([.itemsChanged(items: [item])])
    }

    private var shown: UInt64 { store.live("s").progress?.downloaded ?? store.item("s")!.downloaded }

    func testOnlyALittleIsDownloadedAgain() {
        XCTAssertTrue(SystemDownloads.hardlyStarted(got: 0, of: 0))
        XCTAssertTrue(SystemDownloads.hardlyStarted(got: 5 << 20, of: 1 << 30))
        XCTAssertFalse(SystemDownloads.hardlyStarted(got: 9 << 20, of: 1 << 30))
        XCTAssertFalse(SystemDownloads.hardlyStarted(got: 3 << 20, of: 4 << 20), "the last piece is nearly here")
    }

    func testItCountsBothParts() {
        item.size = 100
        item.downloaded = 7
        var before = Sample.progress(item, 0.07, speed: 5)
        before.status = .downloading
        store.hear([.itemsAdded(items: [item])], [before])
        XCTAssertNil(store.live("s").progress, "what the core said last comes late")
        store.system("s", 20)
        XCTAssertEqual(shown, 27)
        // A piece of 15 is finished: for a moment nobody has it, then the core does.
        store.system("s", 5)
        XCTAssertEqual(shown, 27)
        core(22)
        XCTAssertEqual(shown, 27)
        store.system("s", 8)
        XCTAssertEqual(shown, 30)
        core(60)
        XCTAssertEqual(shown, 60)
        store.system("s", 90)
        XCTAssertEqual(shown, 100, "never more than all of it")
        // Prism has it again.
        item.hold = nil
        core(60)
        XCTAssertEqual(shown, 60)
    }
}

@MainActor
final class PresentTests: XCTestCase {
    override func setUp() { Language.shared.use("en") }

    func testMainAction() {
        XCTAssertEqual(Sample.item("1", "a", status: .downloading).mainAction, .pause)
        XCTAssertEqual(Sample.item("1", "a", status: .paused).mainAction, .start)
        XCTAssertEqual(Sample.item("1", "a", status: .failed).mainAction, .retry)
        XCTAssertEqual(Sample.item("1", "a", status: .completed).mainAction, .open)
    }

    func testATextFromTheCoreIsFilledOnce() {
        let text = CoreText(key: "Limited to {speed}", args: ["speed": "{speed} {x}"], count: nil)
        XCTAssertEqual(t(text), "Limited to {speed} {x}")
    }

    /// Until something is known about a link the list says what the slip says, then that it connects.
    func testWhatIsLookedFor() {
        var video = Sample.item("1", "a", status: .connecting), file = video
        video.kind = .video
        (video.downloaded, file.downloaded, file.size) = (0, 0, nil)
        XCTAssertEqual(video.look().title, "Finding the video…")
        XCTAssertEqual(file.look().title, "Finding out what it is…")
        file.size = 100
        XCTAssertEqual(file.look().title, "Connecting")
        video.downloaded = 5
        XCTAssertEqual(video.look().title, "Connecting", "it goes on after a break")
    }

    func testTheStoredTitleIsShownForAVideo() {
        XCTAssertEqual(Sample.running[1].title, "Severní moře: plavba na sever")
    }
}

@MainActor
final class NavigationTests: XCTestCase {
    func testSameTabGoesBackToItsStart() {
        let nav = Navigation(keeps: false)
        nav.go(.settings)
        nav.push(.settings("network"))
        nav.go(.settings)
        XCTAssertEqual(nav.paths[.settings], [])
    }

    /// Files and the browser say what they are for when the user opens them for the first time. A link or
    /// something shared goes straight where it leads.
    func testAPartIntroducesItselfOnce() throws {
        let prefs = try XCTUnwrap(UserDefaults(suiteName: "intro-test"))
        TabIntro.again(prefs)
        defer { TabIntro.again(prefs) }
        let nav = Navigation(keeps: false)
        nav.introduces = { TabIntro.take($0, prefs) }
        nav.go(.browser)
        XCTAssertNil(nav.cover)
        nav.tap(.files)
        XCTAssertEqual(nav.cover?.id, "intro.files")
        nav.cover = nil
        nav.tap(.browser)
        XCTAssertEqual(nav.cover?.id, "intro.browser")
        nav.cover = nil
        for tab in [Navigation.Tab.files, .browser, .send, .downloads] {
            nav.tap(tab)
            XCTAssertNil(nav.cover, "\(tab) again")
        }
        TabIntro.again(prefs)
        nav.tap(.files)
        XCTAssertEqual(nav.cover?.id, "intro.files", "after the welcome was opened again")
    }

    /// Who puts Prism away and opens it again finds its main screen, not the place from before. What was
    /// written waits in "Add download", which doesn't open by itself.
    func testANewStartIsOnDownloads() {
        UserDefaults.standard.removeObject(forKey: "navigation")
        defer { UserDefaults.standard.removeObject(forKey: "navigation") }
        let nav = Navigation()
        nav.go(.browser)
        nav.push(.tube)
        nav.picked = "one"
        nav.draft = "https://example.com"
        nav.sheet = .add(nav.draft)
        nav.saveNow()
        let next = Navigation()
        next.goOn([])
        XCTAssertEqual(next.tab, .downloads)
        XCTAssertEqual(next.paths, [:])
        XCTAssertNil(next.picked)
        XCTAssertNil(next.sheet)
        XCTAssertEqual(next.draft, "https://example.com")
        // What the versions before have saved.
        let old = #"{"tab":"settings","paths":["browser",[{"tube":{}}]],"draft":"a","adding":true,"before":"files"}"#
        UserDefaults.standard.set(Data(old.utf8), forKey: "navigation")
        XCTAssertEqual(Navigation().tab, .downloads)
        XCTAssertEqual(Navigation().before, .downloads)
        XCTAssertEqual(Navigation().draft, "a")
    }

    /// The app ended between the tap on "Download" and the panel's closing: the download is in the list,
    /// and the panel stood there again with its link.
    func testALinkThatWasDownloadedIsNotWrittenAgain() {
        UserDefaults.standard.removeObject(forKey: "navigation")
        defer { UserDefaults.standard.removeObject(forKey: "navigation") }
        let start = Int64(Date.now.timeIntervalSince1970 * 1000)
        func next(_ items: [Item]) -> Navigation {
            let nav = Navigation(keeps: true)
            nav.goOn([])
            nav.draft = "https://example.com/a.zip"
            nav.sheet = .add(nav.draft)
            nav.saveNow()
            let next = Navigation()
            XCTAssertNil(next.sheet, "not before the list is here")
            next.saveNow()
            next.goOn(items)
            return next
        }
        let used = next([Sample.item("a", "a.zip", added: start + 60000)])
        XCTAssertNil(used.sheet)
        XCTAssertEqual(used.draft, "")
        XCTAssertEqual(Navigation().draft, "", "and it stays so")
        // Another one, or the same link from before: somebody is writing it again.
        for items in [[], [Sample.item("b", "b.zip", added: start + 60000)], [Sample.item("a", "a.zip", added: start - 60000)]] {
            let open = next(items)
            XCTAssertEqual(open.draft, "https://example.com/a.zip")
            XCTAssertNil(open.sheet, "it waits in the panel until that is opened")
        }
    }
}

final class ValuesTests: XCTestCase {
    func testPaths() {
        let v = Values(#"{"a":{"b":{"c":true}},"n":3}"#)
        XCTAssertEqual(v["a.b.c"] as? Bool, true)
        XCTAssertEqual(v["n"] as? Int, 3)
        XCTAssertNil(v["a.x"])
        XCTAssertNil(Values("not json")["a"])
    }
}

final class SharedNameTests: XCTestCase {
    func testNames() {
        XCTAssertEqual(SharedInbox.name("sample.data", ext: "data", torrent: true), "sample.torrent")
        XCTAssertEqual(SharedInbox.name("My.Film.2024", ext: "", torrent: true), "My.Film.2024.torrent")
        XCTAssertEqual(SharedInbox.name("a.torrent", ext: "torrent", torrent: true), "a.torrent")
        XCTAssertEqual(SharedInbox.name("Photo", ext: "HEIC", torrent: false), "Photo.HEIC")
        XCTAssertEqual(SharedInbox.name("list.TXT", ext: "txt", torrent: false), "list.TXT")
    }

    func testATorrentByItsContent() throws {
        func looks(_ text: String) throws -> Bool {
            let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            defer { try? FileManager.default.removeItem(at: url) }
            try Data(text.utf8).write(to: url)
            return SharedInbox.isTorrent(url)
        }
        XCTAssertTrue(try looks("d8:announce9:udp://a:14:infod6:lengthi1eee"))
        XCTAssertFalse(try looks("dear 4:infod"))
        XCTAssertFalse(try looks("d"))
        XCTAssertFalse(try looks(""))
        XCTAssertFalse(SharedInbox.isTorrent(URL(fileURLWithPath: "/nowhere")))
    }
}

final class AnswerTests: XCTestCase {
    private let ask = AnswerCheck(100, 199, 1000, "\"v1\"")

    private func begin(_ range: String?, length: UInt64 = 100, status: Int = 206, etag: String? = nil) -> UInt64? {
        ask.begin(length: length, status: status, range: range, etag: etag, modified: nil)
    }

    func testTheRightPart() {
        XCTAssertEqual(begin("bytes 100-199/1000"), 100)
        XCTAssertEqual(begin("bytes 100-199/1000", etag: "\"v1\""), 100)
        // The system went on after a break: the file has all of it, the answer is about the end.
        XCTAssertEqual(begin("bytes 150-199/1000"), 100)
        XCTAssertEqual(begin("bytes 150-199/1000", length: 50), 150)
        // A server may send less than was asked for.
        XCTAssertEqual(begin("bytes 100-149/1000", length: 50), 100)
    }

    func testAnotherFile() {
        XCTAssertNil(begin("bytes 100-199/1001"), "another size")
        XCTAssertNil(begin("bytes 100-199/*"), "a size nobody knows")
        XCTAssertNil(begin("bytes 100-199/1000", etag: "\"v2\""), "another version")
        XCTAssertNil(begin("bytes 0-99/1000"), "another part")
        XCTAssertNil(begin("bytes 100-299/1000", length: 200), "more than was asked for")
        XCTAssertNil(begin("bytes 100-199/1000", length: 99), "a cut file")
        XCTAssertNil(begin(nil))
        XCTAssertNil(begin(nil, length: 1000, status: 200), "the whole file instead of a part")
    }

    /// A task the user stopped: its file has only the beginning.
    func testTheBeginning() {
        func fits(_ range: String?, length: UInt64 = 40, status: Int = 206, etag: String? = "\"v1\"", encoding: String? = nil) -> Bool {
            ask.hasBeginning(length: length, status: status, range: range, etag: etag, modified: nil, encoding: encoding)
        }
        XCTAssertTrue(fits("bytes 100-199/1000"))
        XCTAssertTrue(fits("bytes 100-199/1000", length: 100))
        XCTAssertFalse(fits("bytes 100-199/1000", length: 0))
        XCTAssertFalse(fits("bytes 100-199/1000", length: 101), "more than was asked for")
        XCTAssertFalse(fits("bytes 150-199/1000"), "nobody knows where the file begins")
        XCTAssertFalse(fits("bytes 100-199/1001"), "another size")
        XCTAssertFalse(fits("bytes 100-199/1000", etag: "\"v2\""), "another version")
        XCTAssertFalse(fits("bytes 100-199/1000", encoding: "gzip"), "other bytes than on the server")
        XCTAssertFalse(fits(nil, status: 200))
    }

    func testTheNameInResumeData() throws {
        func name(_ value: Any) throws -> String? {
            Leftover(resumeData: try PropertyListSerialization.data(fromPropertyList: value, format: .binary, options: 0)).name
        }
        XCTAssertEqual(try name(["NSURLSessionResumeInfoTempFileName": "CFNetworkDownload_a1.tmp"]), "CFNetworkDownload_a1.tmp")
        XCTAssertEqual(try name(["$objects": ["$null", ["x": 1], "/private/var/tmp/CFNetworkDownload_a1.tmp"]]), "CFNetworkDownload_a1.tmp")
        XCTAssertNil(try name(["url": "https://example.com/CFNetworkDownload_a1.tmp?x"]))
        XCTAssertNil(Leftover(resumeData: Data("nonsense".utf8)).name)
    }

    func testTheWholeFile() {
        let whole = AnswerCheck(0, 999, 1000, nil)
        XCTAssertEqual(whole.begin(length: 1000, status: 200, range: nil, etag: nil, modified: nil), 0)
        XCTAssertNil(whole.begin(length: 900, status: 200, range: nil, etag: nil, modified: nil))
        XCTAssertNil(whole.begin(length: 0, status: 206, range: "bytes 0-999/1000", etag: nil, modified: nil))
    }
}

@MainActor
final class QuestionTests: XCTestCase {
    private func waiting(_ id: String, _ hold: Hold?) -> Item { Sample.item(id, id, status: .queued, hold: hold) }

    func testTheQuestionEndsWithTheWaiting() {
        let store = Sample.empty
        store.hear([.mobileDataQuestion(ids: ["1", "2"], size: 10)])
        XCTAssertNotNil(store.mobileData, "the downloads come later")
        store.hear([.itemsAdded(items: [waiting("1", .wifi), waiting("2", .wifi)])])
        XCTAssertEqual(store.mobileData?.ids, ["1", "2"])
        store.hear([.holdsChanged(holds: ["2": .wifi])])
        XCTAssertNotNil(store.mobileData)
        store.hear([.holdsChanged(holds: [:])])
        XCTAssertNil(store.mobileData)
    }

    func testDetailMovesBetweenSheetAndColumn() {
        let nav = Navigation(keeps: false)
        nav.show(item: "a")
        XCTAssertEqual(nav.sheet, .item("a"))
        nav.fit(wide: true)
        XCTAssertNil(nav.sheet)
        XCTAssertEqual(nav.picked, "a")
        nav.fit(wide: false)
        XCTAssertEqual(nav.sheet, .item("a"))
        nav.sheet = nil
        XCTAssertNil(nav.picked)
    }

    func testOnlyTheUserClosesAQuestion() {
        let nav = Navigation(keeps: false)
        var closed: [String] = []
        nav.asked = { closed.append($0) }
        nav.ask(.torrent(source: "magnet:?xt=urn:btih:1"), share: "s1")
        // Another question, a notification or a wider window takes its place: nothing is answered.
        nav.ask(.torrent(source: "magnet:?xt=urn:btih:2"), share: "s2")
        nav.show(item: "a")
        XCTAssertEqual(closed, [])
        nav.ask(.torrent(source: "magnet:?xt=urn:btih:2"), share: "s2")
        nav.closed()
        XCTAssertEqual(closed, ["s2"])
        XCTAssertNil(nav.sheet)
        nav.closed()
        XCTAssertEqual(closed, ["s2"])
    }

    func testTheOpenQuestionGrowsAndEnds() {
        let store = Sample.empty
        store.hear([.itemsAdded(items: [waiting("1", .wifi), waiting("2", .wifi)]), .mobileDataQuestion(ids: ["1"], size: 10)])
        let id = store.mobileData?.id
        store.hear([.mobileDataQuestion(ids: ["1", "2"], size: 20)])
        XCTAssertEqual(store.mobileData?.id, id, "the same sheet stays open")
        XCTAssertEqual(store.mobileData?.size, 20)
        store.answered(["1"])
        XCTAssertNotNil(store.mobileData, "the second one wasn't asked about")
        store.answered(["1", "2"])
        XCTAssertNil(store.mobileData)
    }

    func testSharesFollowTheCore() {
        let store = Sample.empty
        let share = ShareUpdate(id: "s", title: "example.com", state: .working)
        store.hear([.sharesChanged(shares: [share])])
        XCTAssertEqual(store.shares, [share])
        store.hear([.sharesChanged(shares: [])])
        XCTAssertTrue(store.shares.isEmpty)
    }

    /// A name another app gives a file never leads out of our folder and always fits.
    func testNamesFromOtherApps() {
        XCTAssertEqual(Folders.safe("../../etc/a.torrent"), "a.torrent")
        for bad in ["..", ".", "/", ""] { XCTAssertNil(Folders.safe(bad)) }
        XCTAssertNil(Folders.safe(nil))
        let long = Folders.safe(String(repeating: "ř", count: 300) + ".torrent")
        XCTAssertTrue(long?.hasSuffix(".torrent") ?? false)
        XCTAssertLessThan(long?.utf8.count ?? 999, 230)
    }
}

