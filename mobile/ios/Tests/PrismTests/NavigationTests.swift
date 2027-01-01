import Foundation
@testable import Prism
import PrismShared
import XCTest

/// The ways between the parts of the app, and back out of each.
@MainActor
final class WaysTests: XCTestCase {
    private let nav = Navigation(keeps: false)

    /// Prism Tube and the page of its video lie over the browser: a page opened from there must be seen.
    func testAPageIsSeenFromAnywhere() {
        nav.go(.browser)
        nav.push(.tube)
        nav.cover = .player("video")
        nav.openPage("https://example.com")
        XCTAssertEqual(nav.tab, .browser)
        XCTAssertNil(nav.page)
        XCTAssertEqual(nav.paths[.browser], [])
        XCTAssertEqual(nav.browse, "https://example.com")
        // And the way back leads to where the link was.
        XCTAssertTrue(nav.backToTube())
        XCTAssertEqual(nav.paths[.browser], [.tube])
        XCTAssertEqual(nav.page, "video")
        XCTAssertFalse(nav.backToTube(), "only once")
    }

    /// A link that has become a download isn't in the panel again after a restart, also when the app
    /// ends while that panel is only closing. What is written and not used stays.
    func testAUsedLinkDoesNotComeBack() {
        nav.draft = "https://example.com/a.zip"
        nav.sheet = .add(nav.draft)
        XCTAssertEqual(nav.left, "https://example.com/a.zip")
        nav.used = nav.draft
        XCTAssertEqual(nav.left, "")
        // The next link came into the panel before it was gone.
        nav.draft = "https://example.com/b.zip"
        XCTAssertEqual(nav.left, "https://example.com/b.zip")
    }

    /// Turning an iPad moves the open detail into a sheet, but never over something else.
    func testATurnBringsTheDetailOnlyOverItsList() {
        nav.fit(wide: true)
        nav.show(item: "one")
        XCTAssertNil(nav.sheet, "it has its column")
        nav.fit(wide: false)
        XCTAssertEqual(nav.sheet, .item("one"))
        nav.fit(wide: true)
        XCTAssertNil(nav.sheet)
        XCTAssertEqual(nav.picked, "one")

        nav.tap(.browser)
        nav.fit(wide: false)
        XCTAssertNil(nav.sheet, "over a web page")
        nav.fit(wide: true)
        nav.tap(.downloads)
        nav.cover = .player("video")
        nav.fit(wide: false)
        XCTAssertNil(nav.sheet, "over a video")
        nav.fit(wide: true)
        nav.leave()
        nav.sheet = .add("https://example.com")
        nav.fit(wide: false)
        XCTAssertEqual(nav.sheet, .add("https://example.com"), "over what the user writes")
    }

    /// It opened by itself later: after a turn, or at the next start.
    func testADetailThatGaveItsPlaceStaysClosed() {
        nav.fit(wide: false)
        nav.show(item: "one")
        XCTAssertEqual(nav.picked, "one")
        nav.ask(.video(pageUrl: "https://example.com"))
        XCTAssertNil(nav.picked)
        nav.closed()
        nav.fit(wide: false)
        XCTAssertNil(nav.sheet)
    }

    /// Its page asked for the old path and said that the file is no longer there.
    func testTheOpenFileKeepsItsPageUnderItsNewName() {
        nav.cover = .player("/files/a.mp4")
        nav.files(renamed: ["/files/a.mp4": "/files/b.mp4"])
        XCTAssertEqual(nav.page, "/files/b.mp4")
        nav.tap(.files)
        nav.files(renamed: ["/files/b.mp4": "/films/b.mp4"])
        nav.tap(.downloads)
        XCTAssertEqual(nav.page, "/films/b.mp4", "also while it waits on another tab")
    }

    /// The viewer of pictures goes on to the next one when the open one is deleted.
    func testADeletedPictureIsNoPage() {
        var here = true
        nav.isPicture = { _ in here }
        nav.cover = .player("one")
        XCTAssertNil(nav.page)
        here = false
        XCTAssertNil(nav.page, "its download has no file any more")
        XCTAssertEqual(nav.covering, .player("one"))
        nav.covering = nil
        XCTAssertNil(nav.cover)
    }

    func testAPageFromElsewhereHasNoWayToTube() {
        nav.go(.files)
        nav.openPage("https://example.com")
        XCTAssertEqual(nav.tab, .browser)
        XCTAssertFalse(nav.backToTube())
        // A visit elsewhere through the bar's own tab forgets it too.
        nav.go(.browser)
        nav.push(.tube)
        nav.openPage("https://example.com/2")
        nav.tap(.browser)
        XCTAssertFalse(nav.backToTube())
    }

    /// Another tab is as it was left, with the video or the document that stood on it.
    func testTabsStayAsTheyWere() {
        nav.go(.files)
        nav.cover = .player("song")
        nav.under = "folder"
        nav.tap(.downloads)
        XCTAssertNil(nav.page)
        nav.tap(.files)
        XCTAssertEqual(nav.page, "song")
        nav.leave()
        XCTAssertEqual(nav.page, "folder", "back into the folder it was opened from")
        nav.leave()
        XCTAssertNil(nav.page)
        nav.tap(.downloads)
        nav.tap(.files)
        XCTAssertNil(nav.page, "what was left stays left")
    }

    func testAClosedVideoStaysClosed() {
        nav.go(.files)
        nav.cover = .player("video")
        nav.goesOn = { _ in nil }
        nav.tap(.downloads)
        nav.tap(.files)
        XCTAssertNil(nav.page)
        nav.cover = .player("song")
        nav.goesOn = { _ in "the next song" }
        nav.tap(.downloads)
        nav.tap(.files)
        XCTAssertEqual(nav.page, "the next song")
    }

    /// The tab where the user already is leads to its beginning.
    func testTheSameTabGoesToItsBeginning() {
        nav.go(.browser)
        nav.push(.tube)
        nav.cover = .player("video")
        var told: [Navigation.Tab] = []
        nav.again = { told.append($0) }
        nav.tap(.browser)
        XCTAssertNil(nav.page)
        XCTAssertEqual(nav.paths[.browser], [])
        XCTAssertEqual(told, [.browser])
        XCTAssertEqual(nav.turns, 1)
    }

    func testSettingsLeadBack() {
        nav.go(.browser)
        nav.push(.tube)
        nav.cover = .player("video")
        nav.open(settings: "network")
        XCTAssertEqual(nav.before, .browser, "the bar goes on showing it")
        XCTAssertEqual(nav.paths[.settings], [.settings("network")])
        nav.open(settings: "video")
        XCTAssertEqual(nav.before, .browser)
        nav.leaveSettings()
        XCTAssertEqual(nav.tab, .browser)
        XCTAssertEqual(nav.paths[.browser], [.tube])
        XCTAssertEqual(nav.page, "video")
    }

    /// A notification or "Show" leads to a download: nothing may stand over it.
    func testShowingADownloadClosesThePage() {
        nav.fit(wide: true)
        nav.go(.files)
        nav.cover = .player("video")
        nav.show(item: "a")
        XCTAssertEqual(nav.tab, .downloads)
        XCTAssertNil(nav.page)
        XCTAssertEqual(nav.picked, "a")
    }

    /// A folder goes up by one before its page is left; it can't stop the one that comes after it.
    func testAStepInside() {
        nav.cover = .player("folder")
        var deep = 2
        nav.inner = { deep -= 1; return deep >= 0 }
        nav.leave()
        nav.leave()
        XCTAssertEqual(nav.page, "folder")
        nav.leave()
        XCTAssertNil(nav.page)
        nav.cover = .player("folder")
        nav.inner = { true }
        nav.cover = .player("video")
        nav.leave()
        XCTAssertNil(nav.page)
    }

    /// A page or Prism Tube from before came as a surprise under the tab "Browser". It isn't lost: the main
    /// page leads back to it, once.
    func testTheBrowserOpensWithItsMainPage() {
        nav.go(.browser)
        nav.push(.tube)
        nav.cover = .player("video")
        var told: [Navigation.Tab] = []
        nav.again = { told.append($0) }
        nav.tap(.send)
        XCTAssertEqual(told, [])
        nav.tap(.browser)
        XCTAssertEqual(nav.tab, .browser)
        XCTAssertNil(nav.page)
        XCTAssertEqual(nav.paths[.browser], [])
        XCTAssertEqual(told, [.browser], "the tab of the browser goes to its start page too")
        XCTAssertEqual(nav.turns, 0)
        // Away and back once more: still there.
        nav.tap(.files)
        nav.tap(.browser)
        nav.backAside()
        XCTAssertEqual(nav.paths[.browser], [.tube])
        XCTAssertEqual(nav.page, "video")
        XCTAssertNil(nav.aside)
        // Opened anew it has no older place.
        nav.tap(.browser)
        XCTAssertNotNil(nav.aside)
        nav.push(.tube)
        XCTAssertNil(nav.aside)
    }

    /// What was open on the tab the user leaves for the browser is there when they come back.
    func testTheOtherTabKeepsItsPage() {
        nav.go(.files)
        nav.cover = .player("song")
        nav.tap(.browser)
        XCTAssertNil(nav.page)
        nav.tap(.files)
        XCTAssertEqual(nav.page, "song")
    }
}

final class KeptOutTests: XCTestCase {
    /// Sign-ins and passwords don't get into the backup of the phone.
    @MainActor
    func testABackupLeavesItOut() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        Folders.keepOut(folder)
        XCTAssertEqual(try URL(fileURLWithPath: folder.path).resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)
        // One that isn't there yet is no problem.
        Folders.keepOut(folder.appendingPathComponent("not-yet"))
    }
}

final class RelayTests: XCTestCase {
    /// The page of a video is left while its pieces are read: every request ends, whatever comes first.
    func testStoppedWhileItReads() async throws {
        let began = Date()
        for round in 0..<20 {
            let relay = try await Relay.start(proxy: nil, headers: [:])
            // Nobody listens there.
            let addresses = (0..<6).compactMap { relay.address("http://127.0.0.1:9/part\($0)") }
            XCTAssertEqual(addresses.count, 6)
            let asks = addresses.map { a in Task { _ = try? await URLSession.shared.data(from: a) } }
            try await Task.sleep(for: .milliseconds(round * 3))
            relay.stop()
            relay.stop()
            for a in asks { await a.value }
        }
        XCTAssertLessThan(-began.timeIntervalSinceNow, 20, "a request was left waiting")
    }

    func testOnlyItsOwnAddresses() async throws {
        let relay = try await Relay.start(proxy: nil, headers: [:])
        defer { relay.stop() }
        XCTAssertNil(relay.address("file:///etc/passwd"))
        let own = try XCTUnwrap(relay.address("https://example.com/a/list.m3u8?x=1"))
        XCTAssertEqual(own.lastPathComponent, "list.m3u8")
        let list = relay.rewrite("#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\npart1.ts\n", from: URL(string: "https://example.com/a/list.m3u8")!)
        XCTAssertFalse(list.contains("example.com"))
        XCTAssertEqual(list.components(separatedBy: "http://127.0.0.1:").count, 3)
        let (_, answer) = try await URLSession.shared.data(from: XCTUnwrap(URL(string: "http://127.0.0.1:\(own.port ?? 0)/guess/aHR0cDovLzEyNy4wLjAuMTo5Lw/part")))
        XCTAssertEqual((answer as? HTTPURLResponse)?.statusCode, 404)
    }
}
