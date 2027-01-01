import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

final class PhoneNameTests: XCTestCase {
    func testKnownAndUnknownOnes() {
        for (id, name) in [
            ("iPhone17,1", "iPhone 16 Pro"), ("iPhone12,8", "iPhone SE (2nd generation)"), ("iPhone18,4", "iPhone Air"), ("iPhone19,7", "iPhone 18 Pro Max"),
            ("iPad16,2", "iPad mini (A17 Pro)"), ("iPad8,7", "iPad Pro 12.9-inch (3rd generation)"),
            // Newer than Prism, or nonsense: as it is.
            ("iPhone17,9", "iPhone17,9"), ("iPhone30,1", "iPhone30,1"), ("arm64", "arm64"), ("", ""), ("iPad16,", "iPad16,"),
        ] { XCTAssertEqual(Phone.name(id), name) }
    }
}

/// A core that only knows links: what it was asked for, and answers of the test.
nonisolated private final class LinkCore: PrismCore.Prism, @unchecked Sendable {
    struct Confirmed: Equatable, Sendable {
        var urls: [String]
        var names: [String: String]?
        var start: Start
    }

    struct State {
        var confirmed: [Confirmed] = []
        /// Anything asked for about a download that is in the list already.
        var after: [String] = []
        var shares: [String] = []
        /// Says the event of a share before its answer.
        var event: (@Sendable (ShareUpdate) async -> Void)?
    }

    let state = Locked(State())

    init() { super.init(noHandle: NoHandle()) }
    required init(unsafeFromHandle handle: UInt64) { super.init(unsafeFromHandle: handle) }

    override func batchConfirm(id: String, urls: [String], saveDir: String?, start: Start, wifiOnly: Bool?, names: [String: String]?, overMobile: Bool) async throws -> [Item] {
        state.withLock { $0.confirmed.append(Confirmed(urls: urls, names: names, start: start)) }
        return urls.map { Sample.item($0, $0, status: .queued) }
    }

    override func batchSize(id: String, url: String) async -> UInt64? { nil }

    override func changeItem(id: String, change: ItemChange) async throws -> Item {
        state.withLock { $0.after.append("change") }
        return Sample.item(id, id)
    }

    override func startItems(ids: [String]) { state.withLock { $0.after.append("start") } }
    override func moveToQueue(ids: [String], queueId: String?) { state.withLock { $0.after.append("queue") } }

    /// The same text is the same share, as in the real one.
    private func failing(_ id: String) async -> ShareUpdate {
        let event = state.withLock {
            $0.shares.append(id)
            return $0.event
        }
        let update = ShareUpdate(id: id, title: id, state: .failed(text: CoreText(key: "The server took too long to answer. Try it again.", args: [:], count: nil), fix: .retry, url: id))
        await event?(update)
        return update
    }

    override func share(text: String, title: String?) async throws -> ShareUpdate { await failing(text) }
    override func shareRetry(id: String) async -> ShareUpdate? { await failing(id) }
}

/// "Download links": what was typed and chosen there has to be in the answer itself. A link that waits for a
/// connection to be read can't be renamed or moved to a queue afterwards.
@MainActor
final class LinksFormTests: XCTestCase {
    func testNamesAndTheStartGoWithTheAnswer() async throws {
        let links = ["a", "b", "c"].map { PrismCore.Link(url: "https://example.com/\($0)", fileName: $0, size: nil, category: "", text: nil, icon: "file", tint: "type-other") }
        for start in [Start.now, .later, .queue(id: "night")] {
            let core = LinkCore(), store = PrismStore.showing(items: [], core: core)
            let form = LinksForm(Batch(id: "1", pageUrl: nil, links: links))
            form.names = [links[0].url: "mine.zip", links[1].url: "not picked.zip"]
            form.picked = [links[0].url, links[2].url]
            let n = try await form.add(start, store)
            XCTAssertEqual(n, 2)
            let got = core.state.withLock { ($0.confirmed, $0.after) }
            XCTAssertEqual(got.0, [.init(urls: [links[0].url, links[2].url], names: [links[0].url: "mine.zip"], start: start)])
            XCTAssertEqual(got.1, [], "too late for a link that isn't read yet")
        }
    }

    func testWithoutNewNames() async throws {
        let core = LinkCore(), store = PrismStore.showing(items: [], core: core)
        let link = PrismCore.Link(url: "https://example.com/a", fileName: "a", size: nil, category: "", text: nil, icon: "file", tint: "type-other")
        _ = try await LinksForm(Batch(id: "1", pageUrl: nil, links: [link])).add(.now, store)
        // The core reads such links first when there is no connection; one with a name of its own is a file.
        XCTAssertEqual(core.state.withLock { $0.confirmed }, [.init(urls: [link.url], names: nil, start: .now)])
    }
}

@MainActor
final class ToldSharesTests: XCTestCase {
    private var defaults = UserDefaults.standard

    override func setUp() async throws {
        defaults = try XCTUnwrap(UserDefaults(suiteName: "told." + UUID().uuidString))
        // The simulator writes it down all the same.
        defaults.removeObject(forKey: "shares.told")
    }

    override func tearDown() async throws { defaults.removeObject(forKey: "shares.told") }

    func testWhatComesByItselfIsSaidOnce() {
        let told = ToldShares(defaults: defaults)
        XCTAssertTrue(told.say("a"))
        XCTAssertFalse(told.say("a"))
        XCTAssertTrue(told.say("b"))
        // After a restart, too.
        let next = ToldShares(defaults: defaults)
        XCTAssertFalse(next.say("a"))
        for n in 0..<300 { _ = next.say("\(n)") }
        XCTAssertLessThanOrEqual((defaults.array(forKey: "shares.told") ?? []).count, 100)
    }

    /// The event and the answer of the same try, in both orders; and then the user tries once more.
    func testWhatTheUserStartsIsAlwaysSaid() {
        let told = ToldShares(defaults: defaults)
        for turn in 0..<6 {
            let before = told.said
            let event = { told.say("a") }, answer = { told.say("a", since: before) }
            let says = turn % 2 == 0 ? [event(), answer()] : [answer(), event()]
            XCTAssertEqual(says.count { $0 }, 1, "try \(turn): once, never twice and never silence")
        }
    }

    /// The whole way from a tap: "Download" again, the same link shared again, "Try again" on its card.
    func testTheSameLinkAgainSaysItAgain() async throws {
        let core = LinkCore(), notices = Notices()
        let actions = Actions(store: .showing(items: [], core: core), notices: notices, told: ToldShares(defaults: defaults))
        core.state.withLock { $0.event = { update in await MainActor.run { actions.failed(update) } } }
        let link = "https://example.com/gone"
        for way in ["share", "share", "retry", "share", "retry", "retry"] {
            notices.close()
            if way == "share" { await actions.add(link) } else { await actions.retry(share: link) }
            XCTAssertEqual(notices.current?.tone, .danger, way)
            // The one that comes by itself afterwards, or at the next start.
            notices.close()
            actions.failed(ShareUpdate(id: link, title: link, state: .failed(text: CoreText(key: "The server took too long to answer. Try it again.", args: [:], count: nil), fix: .retry, url: link)))
            XCTAssertNil(notices.current, way)
        }
        XCTAssertEqual(core.state.withLock { $0.shares.count }, 6)
    }
}

/// Every language has every text, in the forms it needs and with the same places for numbers and names.
final class LanguageTests: XCTestCase {
    private typealias Catalog = [String: Any]

    private func catalog(_ code: String) throws -> Catalog {
        let url = try XCTUnwrap(AppFiles.url("Texts/\(code).json"), "no texts in \(code)")
        return try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? Catalog)
    }

    private func forms(_ any: Any?) -> [String: String] { (any as? String).map { ["": $0] } ?? any as? [String: String] ?? [:] }

    private func holes(_ s: String) -> Set<String> {
        Set(s.split(separator: "{", omittingEmptySubsequences: false).dropFirst().compactMap { $0.contains("}") ? $0.prefix { $0 != "}" } : nil }.map(String.init))
    }

    func testNothingIsMissing() throws {
        let czech = try catalog("cs")
        XCTAssertGreaterThan(czech.count, 1000)
        for (code, needed) in [("es", ["one", "other"]), ("id", ["other"]), ("zh", ["other"])] {
            let all = try catalog(code)
            // An empty one takes a hint away, and does so in every language.
            let missing = czech.keys.filter { forms(all[$0]).isEmpty || forms(all[$0]).values.contains("") != forms(czech[$0]).values.contains("") }.sorted()
            XCTAssertEqual(missing, [], "\(code): \(missing.count) texts are missing")
            for (key, value) in czech where forms(value)[""] == nil {
                let own = forms(all[key])
                if own[""] == nil { XCTAssertTrue(needed.allSatisfy { own[$0] != nil }, "\(code): \(key)") }
            }
            for (key, value) in all {
                let wanted = holes(key).union(forms(czech[key]).values.flatMap(holes))
                for text in forms(value).values { XCTAssertTrue(holes(text).isSubset(of: wanted), "\(code): \(key) → \(text)") }
            }
        }
    }

    /// What the system itself shows: questions about the camera, the names of shortcuts.
    func testTheSystemsTexts() throws {
        func strings(_ folder: String) throws -> [String: String] {
            let url = try XCTUnwrap(AppFiles.url("\(folder).lproj/InfoPlist.strings"), "no \(folder).lproj")
            // As `gen.py` writes them, one on a line.
            let lines = try String(contentsOf: url, encoding: .utf8).split(separator: "\n").map { $0.components(separatedBy: "\" = \"") }
            XCTAssertTrue(lines.allSatisfy { $0.count == 2 && $0[0].hasPrefix("\"") && $0[1].hasSuffix("\";") }, folder)
            return Dictionary(uniqueKeysWithValues: lines.map { (String($0[0].dropFirst()), String($0[1].dropLast(2))) })
        }
        let english = try strings("en")
        XCTAssertFalse(english.isEmpty)
        for folder in ["cs", "es", "id", "zh-Hans"] {
            let own = try strings(folder)
            XCTAssertEqual(Set(own.keys), Set(english.keys), folder)
            XCTAssertFalse(own.values.contains(""), folder)
        }
        // The app and both extensions tell the system the same languages.
        let config = try XCTUnwrap(AppFiles.url("en.lproj")).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Config")
        guard FileManager.default.fileExists(atPath: config.path) else { return }
        for name in ["Prism", "PrismShare", "PrismWidget"] {
            let info = try PropertyListSerialization.propertyList(from: Data(contentsOf: config.appendingPathComponent(name + "-Info.plist")), options: [], format: nil) as? [String: Any]
            XCTAssertEqual((info?["CFBundleLocalizations"] as? [String]).map(Set.init), ["en", "cs", "es", "id", "zh-Hans"], name)
        }
    }

    func testTheSystemsLanguage() {
        for (system, own) in [
            (["es-MX"], "es"), (["es-419"], "es"), (["id-ID"], "id"), (["in-ID"], "id"), (["zh-Hans-CN"], "zh"), (["zh-CN"], "zh"), (["zh-SG"], "zh"), (["zh"], "zh"),
            (["zh-Hant-TW"], "en"), (["zh-TW"], "en"), (["zh-HK"], "en"), (["zh-MO"], "en"), (["cs-CZ"], "cs"), (["sk-SK"], "cs"), (["de-DE"], "en"), (["en-US", "es-ES"], "en"),
            ([], "en"),
        ] as [([String], String)] {
            XCTAssertEqual(Language.resolve("", preferred: system), own, "\(system)")
        }
        XCTAssertEqual(Language.resolve("zh", preferred: ["cs-CZ"]), "zh")
    }

    func testNumbersAndSizes() {
        defer { Language.shared.use("en") }
        for (code, size, percent) in [("cs", "1,5\u{A0}KB", "45\u{A0}%"), ("id", "1,5\u{A0}KB", "45%"), ("zh", "1.5\u{A0}KB", "45%"), ("es", "1,5\u{A0}KB", "45\u{A0}%")] {
            Language.shared.use(code)
            XCTAssertEqual(Format.bytes(1536), size, code)
            XCTAssertEqual(Format.percent(0.45), percent, code)
        }
    }

    func testApostrophes() {
        Language.shared.use("en")
        XCTAssertEqual(t("There isn't enough space on the device: {size} more is needed.", ["size": "Bob's"]), "There isn’t enough space on the device: Bob's more is needed.")
    }

    /// A form a language doesn't have, and a number in the middle.
    func testCounts() {
        defer { Language.shared.use("en") }
        for code in ["cs", "es", "id", "zh"] {
            Language.shared.use(code)
            for n in [0, 1, 2, 5, 21, 1_000_000] {
                let text = t("{count} downloads", ["count": n])
                XCTAssertFalse(text.contains("{"), "\(code): \(text)")
                XCTAssertNotEqual(text, "\(n) downloads", code)
            }
        }
    }
}
