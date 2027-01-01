import Foundation
import PrismShared
import XCTest

final class FormatTests: XCTestCase {
    override func setUp() { Language.shared.use("en") }

    func testSizes() {
        // A number and its unit stay on one line.
        XCTAssertEqual(Format.bytes(0), "0\u{A0}B")
        XCTAssertEqual(Format.bytes(1023), "1023\u{A0}B")
        XCTAssertEqual(Format.bytes(1536), "1.5\u{A0}KB")
        XCTAssertEqual(Format.bytes(nil), "—")
        // Never "1024 KB".
        XCTAssertEqual(Format.bytes(1024 * 1024 - 20), "1.0\u{A0}MB")
        XCTAssertEqual(Format.bytes(250 << 20), "250\u{A0}MB")
    }

    func testSpeedForTheHero() {
        XCTAssertEqual(Format.speedParts(400).number, "0")
        XCTAssertEqual(Format.speedParts(3 << 20).unit, "MB/s")
    }

    /// Nothing the core or a server says may end the app.
    func testPercentOfNonsense() {
        XCTAssertEqual(Format.percent(.nan), "—")
        XCTAssertEqual(Format.percent(.infinity), "—")
        XCTAssertEqual(Format.percent(nil), "—")
    }

    func testTimes() {
        XCTAssertEqual(Format.eta(42), "42 s")
        XCTAssertEqual(Format.eta(250), "4 min")
        XCTAssertEqual(Format.duration(245), "4 min 5 s")
        XCTAssertEqual(Format.clock(3723), "1:02:03")
        // A server can claim anything.
        XCTAssertFalse(Format.eta(.max).isEmpty)
        XCTAssertFalse(Format.duration(.max).isEmpty)
    }
}

final class LinkTests: XCTestCase {
    func testRoundTrip() {
        let links: [PrismLink] = [
            .add("https://example.com/a b.zip?x=1&y=2#z"), .item("abc-1"), .downloads, .files, .send(nil), .send("192.168.1.20:53317"), .browser("https://example.com/?q=1&r=2"),
            .settings("network"), .settings(nil), .inbox("1"),
        ]
        for l in links { XCTAssertEqual(l.url.flatMap { PrismLink($0) }, l) }
    }

    func testOthersAreRefused() {
        for s in ["https://example.com", "prism://delete?all=1", "prism://add", "prism://item/"] {
            XCTAssertNil(PrismLink(URL(string: s)!), s)
        }
    }
}

/// What the Share extension hands over in an address.
final class SharedLinkTests: XCTestCase {
    private let key = Data("the profile this copy was signed with".utf8)
    private let entry = SharedEntry(text: "https://example.com/a b.mp4?x=1&y=ř#z\nhttps://example.org", title: "Video & co.")

    private func arrived(_ link: SharedLink) -> SharedLink? {
        guard let url = PrismLink.shared(link).url, case .shared(let l) = PrismLink(url) else { return nil }
        return l
    }

    func testItArrivesWhole() {
        let link = SharedLink(entry, key: key)
        XCTAssertEqual(arrived(link), link)
        XCTAssertEqual(arrived(link)?.genuine(key: key), true)
        var plain = entry
        plain.title = nil
        XCTAssertEqual(arrived(SharedLink(plain, key: key))?.genuine(key: key), true)
    }

    /// Only the inbox has room for these; without it the app says so.
    func testWhatDoesNotFit() {
        for entry in [SharedEntry(text: String(repeating: "https://example.com/1 ", count: 900)), SharedEntry(title: "film.mp4", file: "1/film.mp4")] {
            let link = SharedLink(entry, key: key)
            XCTAssertEqual(link.text, "")
            XCTAssertEqual(arrived(link), link)
        }
    }

    /// Any app can open an address of Prism. It must not start a download.
    func testNobodyElseCanWriteIt() {
        let link = SharedLink(entry, key: key)
        XCTAssertFalse(link.genuine(key: Data("another copy".utf8)))
        XCTAssertFalse(link.genuine(key: nil), "a copy without a profile has no secret")
        XCTAssertFalse(SharedLink(entry, key: nil).genuine(key: key))
        XCTAssertFalse(link.genuine(now: Date(timeIntervalSinceNow: 3600), key: key), "an old one")
        let changes: [(inout SharedLink) -> Void] = [
            { $0.text = "https://example.com/other" }, { $0.id = "x" }, { $0.time += 1 }, { $0.proof = "" },
            // The end of one part must not pass for the beginning of the next one.
            { $0.text += $0.title!; $0.title = nil },
        ]
        for change in changes {
            var other = link
            change(&other)
            XCTAssertFalse(other.genuine(key: key))
        }
        XCTAssertNil(PrismLink(URL(string: "prism://share")!), "nothing in it")
    }
}

final class InboxTests: XCTestCase {
    private var folder = URL(fileURLWithPath: "/")

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    }

    override func tearDown() { try? FileManager.default.removeItem(at: folder) }

    func testSaveAndTake() throws {
        let inbox = SharedInbox(folder: folder)
        let entry = SharedEntry(text: "https://example.com/a.zip", title: "A")
        try inbox.save(entry)
        XCTAssertEqual(inbox.all().map(\.text), [entry.text])
        inbox.remove(entry.id)
        XCTAssertTrue(inbox.all().isEmpty)
    }

    /// Only what nobody can ask for any more is deleted.
    func testSweep() throws {
        let inbox = SharedInbox(folder: folder)
        let source = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".mp4")
        try Data("film".utf8).write(to: source)
        let used = try inbox.take(source)
        try inbox.save(SharedEntry(file: used))
        let lost = try inbox.take(source, move: true)
        XCTAssertFalse(FileManager.default.fileExists(atPath: source.path), "moved")
        func names() -> Set<String> { Set((try? FileManager.default.contentsOfDirectory(atPath: inbox.files.path)) ?? []) }
        inbox.sweep()
        XCTAssertEqual(names(), [used, lost], "its entry may be just coming")
        let broken = folder.appendingPathComponent("x.json")
        try Data("{".utf8).write(to: broken)
        inbox.sweep(before: .distantFuture)
        XCTAssertEqual(names(), [used, lost], "an entry that can't be read may have it")
        try FileManager.default.removeItem(at: broken)
        inbox.sweep(before: .distantFuture)
        XCTAssertEqual(names(), [used])
    }

    /// A name from another app never leads out of the folder.
    func testNamesStayInside() throws {
        let inbox = SharedInbox(folder: folder)
        XCTAssertEqual(inbox.url("../../evil").deletingLastPathComponent().standardizedFileURL.path, inbox.files.standardizedFileURL.path)
    }
}

final class SharedPrefsTests: XCTestCase {
    /// The file from the version before has no "notifications": colours and the language still count.
    func testAnOlderFile() throws {
        let old = #"{"language":"cs","theme":"light","accent":"blue","customAccent":"","scale":1.1,"reduceMotion":true,"mobileData":true,"hideNames":true}"#
        let p = try JSONDecoder().decode(SharedPrefs.self, from: Data(old.utf8))
        XCTAssertEqual([p.language, p.theme, p.accent], ["cs", "light", "blue"])
        XCTAssertEqual([p.reduceMotion, p.mobileData, p.hideNames, p.notifications], [true, true, true, true])
        XCTAssertEqual(try JSONDecoder().decode(SharedPrefs.self, from: JSONEncoder().encode(p)), p)
    }
}
