import Foundation
@testable import Prism
import PrismCore
import PrismShared
import WebKit
import XCTest

final class AddressTests: XCTestCase {
    func testNamesOfSites() {
        XCTAssertEqual(Address.host("https://www.wikipedia.org/wiki/X"), "wikipedia.org")
        XCTAssertEqual(Address.host("https://WWW.Example.COM"), "example.com")
        XCTAssertEqual(Address.shown("http://192.168.1.2:8080/a"), "192.168.1.2:8080")
        XCTAssertEqual(Address.letter("https://www.seznam.cz/"), "S")
        XCTAssertTrue((0...6).contains(Address.colour("https://example.com")))
        XCTAssertEqual(Address.colour("https://example.com/a"), Address.colour("http://www.example.com/b"))
        XCTAssertEqual(Address.page("https://a.cz/x?y=1#part"), "https://a.cz/x?y=1")
        XCTAssertEqual(Address.magnet("magnet:?xt=urn:btih:00&dn=Big+Buck%20Bunny"), "Big Buck Bunny")
        XCTAssertNil(Address.magnet("https://a.cz/?dn=x"))
    }

    func testOnlySafeAddressesHaveAPlainOne() {
        XCTAssertEqual(Address.plain("https://a.cz/x"), "http://a.cz/x")
        XCTAssertNil(Address.plain("http://a.cz/x"))
        XCTAssertFalse(Address.isWeb(URL(string: "file:///etc/passwd")!))
        XCTAssertFalse(Address.isWeb(URL(string: "javascript:alert(1)")!))
    }

    func testTheLetterOfASite() {
        XCTAssertEqual(Address.letter("https://cs.wikipedia.org/wiki/Praha"), "W")
        XCTAssertEqual(Address.letter("https://news.bbc.co.uk/"), "B")
        XCTAssertEqual(Address.letter("https://bbc.co.uk/"), "B")
        XCTAssertEqual(Address.letter("https://m.youtube.com/"), "Y")
        XCTAssertEqual(Address.letter("http://192.168.1.10/"), "1")
        XCTAssertEqual(Address.letter("http://localhost/"), "L")
    }

    /// After a no the page is quiet until the user taps something on it.
    func testANoLastsUntilTheNextTap() {
        let now = Date()
        var page = FileGuard()
        XCTAssertTrue(page.asks(picked: .distantPast), "it may ask, nothing comes without an answer")
        page.refuse(now: now)
        XCTAssertFalse(page.asks(picked: now.addingTimeInterval(-1)), "the tap that led to the question")
        XCTAssertTrue(page.asks(picked: now.addingTimeInterval(1)), "another tap")
        page.refuse(now: now.addingTimeInterval(2))
        XCTAssertFalse(page.asks(picked: now.addingTimeInterval(1)))
        page.reset()
        XCTAssertTrue(page.asks(picked: .distantPast), "the user went elsewhere")
    }

    /// More files at once are one question, the same one again isn't another, and there is an end to it.
    func testFilesOfOneQuestion() {
        var left: [String] = []
        func wish(_ n: Int, _ size: UInt64?) -> FileWish { FileWish(key: "\(n)", name: "\(n).zip", size: size, host: "a.cz", take: { _ in }, leave: { left.append("\(n)") }) }
        let all = FileWishes(wish(0, 5))
        XCTAssertEqual(all.size, 5)
        all.add(wish(0, 5))
        XCTAssertEqual(all.list.count, 1)
        XCTAssertEqual(left, ["0"], "somebody waits for an answer about it")
        all.add(wish(1, 7))
        XCTAssertEqual(all.size, 12)
        all.add(wish(2, nil))
        XCTAssertNil(all.size)
        for n in 3..<200 { all.add(wish(n, 1)) }
        XCTAssertEqual(all.list.count, 50)
        XCTAssertEqual(left.count, 151)
    }

    func testYouTube() {
        XCTAssertTrue(Address.isYouTube("https://m.youtube.com/watch?v=1"))
        XCTAssertTrue(Address.isYouTube("https://youtu.be/1"))
        XCTAssertFalse(Address.isYouTube("https://notyoutube.com/watch?v=1"))
        XCTAssertFalse(Address.isYouTube("https://youtube.com.evil.cz/watch?v=1"))
    }

    private func cookie(_ name: String, _ domain: String, path: String = "/", secure: Bool = false, until: Date? = nil) -> HTTPCookie {
        var p: [HTTPCookiePropertyKey: Any] = [.name: name, .value: "1", .domain: domain, .path: path]
        if secure { p[.secure] = "TRUE" }
        if let until { p[.expires] = until }
        return HTTPCookie(properties: p)!
    }

    /// What goes to a server with a download is only what the browser itself would send there.
    func testCookiesOfOtherSitesStayHome() {
        let all = [
            cookie("own", "files.example.com"), cookie("wide", ".example.com"), cookie("deep", ".example.com", path: "/private"),
            cookie("other", "example.org"), cookie("fake", "ample.com"), cookie("safe", ".example.com", secure: true),
            cookie("old", ".example.com", until: Date(timeIntervalSinceNow: -5)), cookie("sibling", "www.example.com"),
        ]
        func sent(_ url: String) -> Set<String> {
            Set((Address.cookies(all, for: URL(string: url)!) ?? "").split(separator: ";").map { String($0.split(separator: "=")[0]).trimmingCharacters(in: .whitespaces) })
        }
        XCTAssertEqual(sent("https://files.example.com/a.zip"), ["own", "wide", "safe"])
        XCTAssertEqual(sent("http://files.example.com/a.zip"), ["own", "wide"])
        XCTAssertEqual(sent("https://files.example.com/private/a.zip"), ["own", "wide", "safe", "deep"])
        XCTAssertEqual(sent("https://files.example.com/privateer"), ["own", "wide", "safe"])
        XCTAssertNil(Address.cookies(all, for: URL(string: "https://elsewhere.net/")!))
    }
}

final class PageReportTests: XCTestCase {
    func testAStrangersMessage() {
        XCTAssertNil(PageReport("text"))
        XCTAssertNil(PageReport(["frame": 5]))
        XCTAssertNil(PageReport(["frame": String(repeating: "x", count: 100)]))
        let r = PageReport(["frame": "f", "top": true, "url": "https://a.cz", "hidden": "yes", "links": [
            ["url": "https://a.cz/v.mp4", "tag": "video", "size": -5, "duration": Double.infinity, "mime": 7],
            ["url": 3, "tag": "a"], ["tag": "a"], "text",
            ["url": "https://a.cz/" + String(repeating: "x", count: 9000), "tag": "a"],
        ] as [Any]] as [String: Any])
        // One odd thing in the list and it isn't a list of links: nothing of it is taken.
        XCTAssertEqual(r?.links.count, 0)
        let good = PageReport(["frame": "f", "links": [
            ["url": "https://a.cz/v.mp4", "tag": "video", "size": -5, "duration": Double.infinity, "mime": 7], ["tag": "a"],
            ["url": "https://a.cz/" + String(repeating: "x", count: 9000), "tag": "a"], ["url": "https://a.cz/b.zip", "tag": "a", "text": "B", "size": 12],
        ] as [[String: Any]]] as [String: Any])
        XCTAssertEqual(good?.links.map(\.url), ["https://a.cz/v.mp4", "https://a.cz/b.zip"])
        XCTAssertNil(good?.links[0].size)
        XCTAssertNil(good?.links[0].duration)
        XCTAssertNil(good?.links[0].mime)
        XCTAssertEqual(good?.links[1].size, 12)
        XCTAssertEqual(good?.hidden, false)
    }

    func testNoMoreThanFourHundredLinks() {
        let many = (0..<5000).map { ["url": "https://a.cz/\($0).zip", "tag": "a"] as [String: Any] }
        XCTAssertEqual(PageReport(["frame": "f", "links": many])?.links.count, PageReport.most)
    }

    func testTheElementUnderTheFinger() {
        let t = TouchedElement(["touched": ["link": "https://a.cz", "picture": "", "media": 5, "text": String(repeating: "a", count: 900)] as [String: Any]])
        XCTAssertEqual(t?.link, "https://a.cz")
        XCTAssertNil(t?.picture)
        XCTAssertNil(t?.media)
        XCTAssertEqual(t?.text?.count, 200)
        XCTAssertNil(TouchedElement(["frame": "f"]))
    }

    /// The script is a text to the compiler: this at least sees that nothing is cut off.
    func testTheScriptIsWhole() {
        let s = PageScript.source
        XCTAssertTrue(s.contains(#"/\\.(m3u8|mpd"#.replacingOccurrences(of: #"\\"#, with: #"\"#)))
        XCTAssertTrue(s.contains(#"replace(/\d+/g, '#')"#))
        XCTAssertEqual(s.filter { $0 == "{" }.count, s.filter { $0 == "}" }.count)
    }
}

final class StreamPiecesTests: XCTestCase {
    private func kept(_ urls: [String], tag: String = "request") -> [String] {
        StreamPieces.without(urls.map { PageLink(url: $0, text: nil, tag: tag, mime: nil, size: nil, duration: nil) }).map(\.url)
    }

    func testPiecesOfAStream() {
        let master = "https://cdn.a.cz/v/1/master.m3u8"
        XCTAssertEqual(kept([master, "https://cdn.a.cz/v/1/720p/index.m3u8", "https://cdn.a.cz/v/1/720p/001.ts", "https://cdn.a.cz/v/1/init.mp4"]), [master])
        // Another video of the same server.
        let other = "https://cdn.a.cz/v/2/master.m3u8"
        XCTAssertEqual(kept([master, other]), [master, other])
        XCTAssertEqual(kept([master, "https://cdn.a.cz/whole/film.mp4"]).count, 2)
    }

    func testAFolderNamedByAnID() {
        let id = "https://vod.a.cz/d62ae05f-fdd9-44ca-92e6-b5abafc3be46/v2"
        XCTAssertEqual(kept(["\(id)/av/primary/playlist.m3u8", "\(id)/av/d62/media.m3u8", "\(id)/remux/segment.mp4"]), ["\(id)/av/primary/playlist.m3u8"])
    }

    func testWhatIsInThePageStays() {
        let urls = ["https://a.cz/v/1/master.m3u8", "https://a.cz/v/1/film.mp4"]
        XCTAssertEqual(kept(urls, tag: "a"), urls)
    }
}

final class PageAskTests: XCTestCase {
    func testAPageThatAsksAgainAndAgain() {
        var g = DialogGuard()
        let now = Date()
        XCTAssertFalse(g.ask(now: now).often)
        XCTAssertFalse(g.ask(now: now.addingTimeInterval(1)).often)
        XCTAssertTrue(g.ask(now: now.addingTimeInterval(2)).often, "the third one can be the last")
        // Slowly is all right.
        XCTAssertFalse(g.ask(now: now.addingTimeInterval(200)).often)
        g.silence()
        XCTAssertFalse(g.ask(now: now.addingTimeInterval(900)).show)
        g.reset()
        XCTAssertTrue(g.ask(now: now.addingTimeInterval(901)).show)
    }

    @MainActor func testExactlyOneAnswer() {
        var answers = 0
        let ask = PageAsk(.confirm("?"), host: "a.cz") { _ in answers += 1 }
        ask.answer(.yes)
        ask.answer(.no)
        XCTAssertEqual(answers, 1)
    }

    @MainActor func testLeavingAPageAnswersItsQuestions() {
        let tab = BrowserTab(url: "https://a.cz")
        var said: [Bool] = []
        for _ in 0..<3 { tab.ask(PageAsk(.confirm("?"), host: "a.cz") { if case .yes = $0 { said.append(true) } else { said.append(false) } }) }
        tab.dropAsks()
        XCTAssertEqual(said, [false, false, false])
        XCTAssertTrue(tab.asks.isEmpty)
    }

    func testErrors() {
        func made(_ code: Int, _ domain: String = NSURLErrorDomain) -> PageFailure? { PageFailure(NSError(domain: domain, code: code), url: "https://a.cz/x") }
        XCTAssertNil(made(NSURLErrorCancelled), "stopping is no error")
        XCTAssertNil(made(102, "WebKitErrorDomain"), "it became a download")
        XCTAssertEqual(made(NSURLErrorServerCertificateUntrusted)?.kind, .certificate)
        XCTAssertEqual(made(NSURLErrorServerCertificateHasBadDate)?.kind, .certificate)
        XCTAssertEqual(made(NSURLErrorCannotFindHost)?.kind, .unknownSite)
        XCTAssertEqual(made(NSURLErrorNotConnectedToInternet)?.kind, .offline)
        XCTAssertEqual(made(-12345)?.kind, .other)
        XCTAssertNil(made(NSURLErrorServerCertificateUntrusted)?.plain, "nobody offers a way around a certificate")
    }

    /// The site answered with an error and nothing to read.
    func testAnswersWithoutAPage() {
        for (codes, kind) in [([404, 410], PageFailure.Kind.missing), ([401, 403, 451], .closed), ([408, 504], .slow), ([429, 500, 502, 503], .broken), ([400, 418], .other)] {
            for code in codes {
                let f = PageFailure(code: code, url: "https://a.cz/x")
                XCTAssertEqual(f.kind, kind, "\(code)")
                XCTAssertEqual(f.code, code)
                XCTAssertEqual(f.detail, "HTTP \(code)")
            }
        }
    }
}

@MainActor
final class BrowserModelTests: XCTestCase {
    private var prefs: UserDefaults!
    private var folder: URL!

    override func setUp() async throws {
        prefs = UserDefaults(suiteName: "browser-tests")
        for key in ["browser.zoom", "browser.dark", "browser.youtube"] { prefs.removeObject(forKey: key) }
        folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    }

    override func tearDown() async throws { try? FileManager.default.removeItem(at: folder) }

    private func make() -> BrowserModel {
        BrowserModel(store: Sample.empty, nav: Navigation(keeps: false), notices: Notices(), shots: PageShots(folder: folder), prefs: prefs)
    }

    func testThereIsAlwaysATab() {
        let b = make()
        let a = b.newTab()
        b.close(a)
        XCTAssertEqual(b.tabs.count, 1)
        XCTAssertNotEqual(b.currentID, a.id)
        XCTAssertTrue(b.current!.atStart)
    }

    func testAClosedTabComesBackToItsPlace() async throws {
        let notices = Notices()
        let b = BrowserModel(store: Sample.empty, nav: Navigation(keeps: false), notices: notices, shots: PageShots(folder: folder), prefs: prefs)
        let one = b.newTab(show: false), two = BrowserTab(url: "https://b.cz", title: "B")
        _ = b.newTab(show: false)
        b.adopt(two, at: 1)
        b.close(two)
        XCTAssertEqual(b.tabs.count, 2)
        await notices.current?.button?.action()
        XCTAssertEqual(b.tabs[1].id, two.id)
        XCTAssertEqual(b.tabs[0].id, one.id)
    }

    func testClosingGoesBackToTheTabItCameFrom() {
        let b = make()
        let first = b.newTab(), second = b.newTab()
        let child = b.newTab(opener: first)
        XCTAssertEqual(b.tabs.map(\.id), [first.id, child.id, second.id], "next to its page")
        b.close(child)
        XCTAssertEqual(b.currentID, first.id)
    }

    /// Nothing of private tabs may get to the disk or come back.
    func testPrivateTabsAreGoneForGood() {
        let notices = Notices()
        let b = BrowserModel(store: Sample.empty, nav: Navigation(keeps: false), notices: notices, shots: PageShots(folder: folder), prefs: prefs)
        b.newTab()
        let secret = BrowserTab(url: "https://secret.cz", isPrivate: true)
        b.adopt(secret, at: 0)
        XCTAssertEqual(b.publicTabs.count, 1)
        b.close(secret)
        XCTAssertNil(notices.current, "no offer to bring it back")
        XCTAssertTrue(b.privateTabs.isEmpty)
        XCTAssertFalse(b.showsPictures(of: secret))
    }

    func testWindowsOnlyAfterATouch() {
        let b = make()
        let tab = b.newTab()
        XCTAssertNil(b.window(from: tab, url: "https://ad.cz", touched: false, configuration: WKWebViewConfiguration()))
        XCTAssertEqual(tab.blocked, ["https://ad.cz"])
        for i in 0..<100 { _ = b.window(from: tab, url: "https://ad.cz/\(i)", touched: false, configuration: WKWebViewConfiguration()) }
        XCTAssertEqual(tab.blocked.count, 20)
        XCTAssertEqual(b.tabs.count, 1)
    }

    func testFindsOfAllFrames() async throws {
        let tab = BrowserTab(url: "https://a.cz")
        var asked: [[String]] = []
        func link(_ u: String) -> PageLink { PageLink(url: u, text: nil, tag: "a", mime: nil, size: nil, duration: nil) }
        func count(_ url: String, _ title: String, _ links: [PageLink]) async -> [PageFind] {
            asked.append(links.map(\.url))
            return links.map { PageFind(url: $0.url, name: "x", kind: .file, size: nil, label: nil, icon: "file", tint: "neutral") }
        }
        tab.heard(PageReport(frame: "inner", top: false, links: [link("https://a.cz/2")]), count: count)
        tab.heard(PageReport(frame: "main", links: [link("https://a.cz/1")]), count: count)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(asked, [["https://a.cz/1", "https://a.cz/2"]], "asked once, the page itself first")
        XCTAssertEqual(tab.finds.count, 2)
        tab.forgetFinds()
        XCTAssertTrue(tab.finds.isEmpty)
    }

    /// The button on a page has one face for each page: what comes and goes there doesn't change it.
    func testTheButtonStaysAsItIs() async throws {
        let page = "https://www.youtube.com/watch?v=abc"
        let tab = BrowserTab(url: page)
        func find(_ url: String, _ kind: FindKind) -> PageFind { PageFind(url: url, name: "x", kind: kind, size: nil, label: nil, icon: "video", tint: "type-video") }
        var there = [find(page, .videoPage)]
        func tell(_ wait: Int = 400) async throws {
            tab.heard(PageReport(frame: "main", links: [PageLink(url: "https://a.cz/x", text: nil, tag: "a", mime: nil, size: nil, duration: nil)])) { _, _, _ in there }
            try await Task.sleep(for: .milliseconds(wait))
        }
        try await tell()
        there.append(find("https://a.cz/1.m3u8", .stream))
        try await tell()
        var text = FindsText(finds: tab.finds, hidden: tab.hiddenVideo)
        XCTAssertEqual([text.count, text.one == nil ? 0 : 1], [1, 1], "its stream is the same video")
        XCTAssertFalse(tab.findsMany)
        // The words were folded away: they come back with the next video, not sooner.
        tab.findsQuiet = true
        try await tell()
        XCTAssertTrue(tab.findsQuiet)
        // For a moment nothing is there.
        let had = there
        there = []
        try await tell()
        XCTAssertEqual(tab.finds.count, 2, "the player only changes what it plays")
        there = had
        try await tell()
        XCTAssertEqual(tab.finds.count, 2)
        tab.turned()
        XCTAssertFalse(tab.findsQuiet)
        there = []
        try await tell()
        XCTAssertEqual(tab.finds.count, 2, "the button doesn't blink between two videos")
        XCTAssertTrue(tab.isTurning, "a tap waits for the new page")
        try await Task.sleep(for: .milliseconds(1200))
        XCTAssertFalse(tab.isTurning)
        XCTAssertTrue(tab.finds.isEmpty, "the new page has none")
        // In a list a video plays under the finger. That is no video of the page.
        text = FindsText(finds: BrowserTab.worth([find("https://a.cz/2.m3u8", .stream)], hidden: true, on: "https://m.youtube.com/").finds, hidden: false)
        XCTAssertEqual(text.count, 0)
        XCTAssertTrue(BrowserTab.worth([], hidden: true, on: "https://a.cz").hidden)
        XCTAssertFalse(BrowserTab.worth([], hidden: true, on: "https://x.com/home", site: true).hidden)
        // A whole channel isn't called a video.
        let words = { (url: String) in FindsText.verb([find(url, .videoPage)]) }
        XCTAssertEqual(words(page), t("Download video"))
        XCTAssertEqual(words("https://m.youtube.com/@blender/videos"), t("Download playlist"))
        XCTAssertEqual(words("https://www.youtube.com/playlist?list=PL1"), t("Download playlist"))
    }

    func testTheProxyFromSettings() {
        let json = #"{"proxy":{"mode":"socks5","address":"10.0.0.1:1080"},"connection":{}}"#
        XCTAssertTrue(BrowserModel.hasProxy(BrowserModel.proxyJSON(json) ?? ""))
        XCTAssertFalse(BrowserModel.hasProxy(BrowserModel.proxyJSON(#"{"proxy":{"mode":"system","address":""}}"#) ?? ""))
        XCTAssertNil(BrowserModel.proxyJSON("{}"))
        #if !ISIM
        XCTAssertNotNil(PageProxy(#"{"mode":"http","address":"proxy.a.cz:3128"}"#))
        XCTAssertEqual(PageProxy.place("socks5://10.0.0.1", mode: "socks5")?.0, "10.0.0.1")
        #endif
        XCTAssertFalse(make().showsPictures(of: BrowserTab()) && Sample.empty.settings == nil, "without settings nothing is known")
    }

    /// Which files of a torrent are wanted is asked also when the address doesn't say it is one.
    func testATorrentIsKnownByWhatTheServerSays() {
        XCTAssertTrue(BrowserModel.isTorrent(mime: "application/x-bittorrent", name: "get"))
        XCTAssertTrue(BrowserModel.isTorrent(mime: "Application/X-BitTorrent", name: nil))
        XCTAssertTrue(BrowserModel.isTorrent(mime: "application/octet-stream", name: "Reky.TORRENT"))
        XCTAssertFalse(BrowserModel.isTorrent(mime: "application/zip", name: "torrent.zip"))
        XCTAssertFalse(BrowserModel.isTorrent(mime: nil, name: nil))
    }

    func testNamesOfFilesFromPages() {
        XCTAssertEqual(PageKeeper.name("../../etc/passwd"), "passwd")
        XCTAssertEqual(PageKeeper.name("report: 1.pdf"), " 1.pdf".trimmingCharacters(in: .whitespaces))
        XCTAssertEqual(PageKeeper.name("..."), "download")
        XCTAssertEqual(PageKeeper.name(""), "download")
        XCTAssertEqual(PageKeeper.name(String(repeating: "a", count: 500) + ".zip").count, 120)
    }

    func testTheSizeOfTextStaysReasonable() {
        let b = make()
        b.zoom(9)
        XCTAssertEqual(b.zoom, 2)
        XCTAssertEqual(make().zoom, 2, "kept")
        b.zoom(0)
        XCTAssertEqual(b.zoom, 0.5)
    }
}

final class SuggestionsTests: XCTestCase {
    private func made(_ kind: SuggestionKind, _ title: String, _ url: String = "") -> Suggestion { Suggestion(kind: kind, title: title, url: url.isEmpty ? "https://find.cz/?q=\(title)" : url) }

    /// Between two letters the list doesn't go empty and shows nothing that no longer fits.
    func testEarlierSuggestionsStayWhileTheyFit() {
        let earlier = [
            made(.history, "Mapy", "https://praha.eu/"), made(.search, "pra"), made(.search, "praha"), made(.search, "pravda"),
            made(.bookmark, "Zprávy", "https://zpravy.cz/"),
        ]
        let now = [made(.search, "prah")]
        XCTAssertEqual(Suggestions.join(now, earlier, for: "prah").map(\.title), ["prah", "Mapy", "praha"])
        XCTAssertEqual(Suggestions.join([], earlier, for: " ").count, 0)
        XCTAssertEqual(Suggestions.join([made(.search, "praha")], earlier, for: "praha").map(\.title), ["praha", "Mapy"])
    }
}

/// A core that takes every address for the page of a video.
nonisolated private final class VideoCore: PrismCore.Prism, @unchecked Sendable {
    init() { super.init(noHandle: NoHandle()) }
    required init(unsafeFromHandle handle: UInt64) { super.init(unsafeFromHandle: handle) }
    override func isVideoPage(url: String) -> Bool { true }
}

/// The account for YouTube in the browser.
@MainActor
final class AccountTests: XCTestCase {
    /// Only the name of the cookie says it, and only one of YouTube.
    func testWhoIsSignedIn() async throws {
        XCTAssertTrue(GoogleAccount.isSignedIn([("YSC", ".youtube.com"), ("LOGIN_INFO", ".youtube.com")]))
        XCTAssertTrue(GoogleAccount.isSignedIn([("LOGIN_INFO", "youtube.com")]))
        XCTAssertTrue(GoogleAccount.isSignedIn([("LOGIN_INFO", "m.YouTube.com")]))
        for other in [[], [("YSC", ".youtube.com")], [("LOGIN_INFO", ".notyoutube.com")], [("LOGIN_INFO", "youtube.com.evil.cz")], [("SID", ".google.com")]] as [[GoogleAccount.Name]] {
            XCTAssertFalse(GoogleAccount.isSignedIn(other), "\(other)")
        }
        var kept: [GoogleAccount.Name] = [("LOGIN_INFO", ".youtube.com")]
        let account = GoogleAccount { kept }
        XCTAssertFalse(account.on)
        await account.look()
        XCTAssertTrue(account.on)
        kept = []
        await account.look()
        XCTAssertFalse(account.on)
    }

    /// Signing out takes the data of Google and YouTube, and of nobody else.
    func testWhatSigningOutDeletes() {
        for host in ["google.com", "accounts.google.com", "youtube.com", "m.youtube.com", "google.cz", "accounts.google.co.uk", "google.com.br", "Google.com"] {
            XCTAssertTrue(GoogleAccount.owns(host), host)
        }
        for host in ["", "google", "com", "notgoogle.com", "google.evil.com", "google.com.evil.cz", "youtube.com.evil.cz", "myyoutube.com", "youtube.cz", "googleusercontent.com", "google.shop", "seznam.cz"] {
            XCTAssertFalse(GoogleAccount.owns(host), host)
        }
    }

    func testItsPages() {
        XCTAssertEqual(GoogleAccount.Page.allCases.map(\.url), [
            "https://m.youtube.com/", "https://m.youtube.com/feed/subscriptions", "https://m.youtube.com/feed/history", "https://m.youtube.com/feed/playlists",
        ])
        let parts = URLComponents(string: GoogleAccount.signIn)
        XCTAssertEqual(parts?.host, "accounts.google.com")
        XCTAssertEqual(parts?.queryItems?.first { $0.name == "continue" }?.value, "https://m.youtube.com/")
    }

    /// Who came for their account stays in the browser, also with "YouTube links open in Prism Tube".
    func testItsPagesStayInTheBrowser() throws {
        let prefs = try XCTUnwrap(UserDefaults(suiteName: "account-tests")), account = GoogleAccount { [] }
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let b = BrowserModel(store: .showing(items: [], core: VideoCore()), nav: Navigation(keeps: false), notices: Notices(), shots: PageShots(folder: folder), prefs: prefs, account: account)
        let video = "https://m.youtube.com/watch?v=1"
        func tab(_ url: String, from opener: BrowserTab? = nil) -> BrowserTab {
            let tab = BrowserTab(url: url)
            tab.opener = opener?.id
            b.adopt(tab, at: b.tabs.count)
            return tab
        }
        let mine = tab("https://accounts.google.com/x"), other = tab("https://example.com")
        account.tabs = [mine.id]
        let child = tab(video, from: mine), grandchild = tab(video, from: child)
        b.youtube("tube")
        for t in [mine, child, grandchild] { XCTAssertFalse(b.wantsTube(video, tab: t)) }
        XCTAssertTrue(b.wantsTube(video, tab: other))
        b.youtube("ask")
        XCTAssertFalse(b.offersTube(child))
        XCTAssertTrue(b.offersTube(tab(video)))
        b.youtube("tube")
        // It has gone somewhere else: a link there is a link as any other.
        mine.url = "https://example.com"
        XCTAssertTrue(b.wantsTube(video, tab: mine))
        prefs.removeObject(forKey: "browser.youtube")
    }
}
