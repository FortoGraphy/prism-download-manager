import Foundation

// Standalone, deterministic checks. Every request, launch, and clock is mocked.
// No app, active Safari profile, network, or user data is needed.
private let epoch: Int64 = 1_800_000_000_000
private let accepted: Object = ["ok": true, "accepted": true]
private let connected: Object = ["ok": true, "app": ["version": "1.4.3"]]
private let offline: Object = ["ok": false, "error": ["code": "app_not_running"]]
private let baseSettings: Object = [
    "captureEnabled": true, "extensions": ["ZIP", "R0?", "tar*"],
    "excludedSites": ["*.skip.example", "images.example/Private/", "https://files.example/no/*"],
    "holdToCapture": false, "bypassKey": "alt"
]
private let manual: Object = [
    "action": "download", "source": "contextMenu", "incognito": false,
    "url": "https://files.example/download.ZIP?key=a%2Bb&mode=1#ignored"
]
private let auto = manual.replacing([
    "source": "capture", "deadline": epoch + 12000,
    "pageUrl": "https://origin.example/?s=secret"
])
private extension Dictionary where Key == String, Value == Any {
    func replacing(_ changes: Object) -> Object { merging(changes) { _, new in new } }
}

private class FakePrism {
    var requests = [Object]()
    var launches = 0
    var time = epoch
    var requestError: BridgeError?
    var launchError: BridgeError?
    var replies: [Object]

    init(_ replies: [Object] = []) { self.replies = replies }

    func handle(_ input: Object) -> ResultMessage {
        let bridge = SafariBridge(request: { request in
            self.requests.append(request)
            if let error = self.requestError { throw error }
            guard !self.replies.isEmpty else { throw BridgeError.unavailable }
            return self.replies.removeFirst()
        }, launch: {
            self.launches += 1
            if let error = self.launchError { throw error }
        }, now: { self.time })
        return bridge.handle(input)
    }
}

@main
struct BridgeTests {
    private static var total = 0
    private static var failed = 0
    private static func check(_ success: Bool, _ name: String, line: Int = #line) {
        total += 1
        if !success {
            failed += 1
            print("FAIL at line \(line): \(name)")
        }
    }

    private static func testFraming() throws {
        let host = URL(fileURLWithPath: "/Users/Example/Applications/Prism Download Manager.app")
        let bundle = host.appendingPathComponent("Contents/PlugIns/PrismSafari.appex")
        check(PrismHost.containingApp(of: bundle).path == host.path, "resolve the enclosing application")
        let id = "req-01"
        let packet: Object = ["id": id, "ok": true, "name": "資料.zip"]
        let frame = try PrismHost.frame(packet)
        let size = frame.prefix(4).enumerated().reduce(0) { $0 | (Int($1.element) << (8 * $1.offset)) }
        check(size == frame.count - 4, "native byte length includes multibyte UTF-8")
        let result = try PrismHost.decode(frame, id: id)
        check(result["name"] as? String == "資料.zip", "UTF-8 round trip")
        check((try? PrismHost.decode(frame, id: "unrelated")) == nil, "mismatched response ID")
        let invalidFrames: [Data] = [
            Data(), Data([1, 0, 0]), Data([0, 0, 0, 0]), Data([1, 0, 0, 0, 0xff]),
            Data([2, 0, 0, 0, 91, 93]), frame.dropLast(), frame + frame,
            try PrismHost.frame(["ok": true]), try PrismHost.frame(["id": id]),
            try PrismHost.frame(["id": id, "ok": "true"]),
            Data(repeating: 0, count: 1_048_580)
        ]
        for (index, candidate) in invalidFrames.enumerated() {
            check((try? PrismHost.decode(candidate, id: id)) == nil, "reject malformed frame #\(index)")
        }
        let oversize = String(repeating: "a", count: 1_048_576)
        check((try? PrismHost.frame(["id": id, "name": oversize])) == nil, "outgoing frame limit")
    }

    private static func testFiltering() {
        let badLinks: [Any] = [
            NSNull(), 12, [], "", "relative/file.zip", "file:///tmp/test", "data:text/plain,hi",
            "javascript:alert(1)", "blob:https://files.example/xyz", "ftp://files.example/f",
            "https:///file.zip", "https://user@files.example/a", "https://u:p@files.example/a",
            "https://files.example:0/a", "https://files.example:65536/a",
            "https://files.example/f\nolder/name", "https://files.example/f\\name",
            "https://files.example/" + String(repeating: "a", count: 32769)
        ]
        let fake = FakePrism()
        for (index, url) in badLinks.enumerated() {
            check(!fake.handle(manual.replacing(["url": url])).ok, "reject bad URL #\(index)")
        }
        for request in [[:], ["action": "open"], manual.replacing(["source": "control"]),
                        manual.replacing(["action": "batch"]), manual.replacing(["source": NSNull()])] {
            check(!fake.handle(request).ok, "reject unsupported action or source")
        }
        check(fake.requests.isEmpty && fake.launches == 0, "invalid requests never contact the app")
        let valid = ["https://[::1]:1234/archive.tar", "http://files.example:80/x.zip", "https://example.org"]
        for url in valid { check(SafariBridge.webURL(url) != nil, "allow \(url)") }
    }

    private static func testManual() {
        let extra: Object = [
            "type": "control", "method": "POST", "cookies": "secret", "referrer": "private",
            "headers": ["Cookie": "secret"], "pageUrl": "https://origin.example/",
            "id": 7, "filename": "../../private", "deadline": epoch + 100000,
            "incognito": true
        ]
        let fake = FakePrism([connected, accepted.replacing(["session": "secret"])])
        let reply = fake.handle(manual.replacing(extra))
        check(reply.ok && fake.requests.count == 2 && fake.launches == 0, "explicit send")
        check(Set(reply.dictionary.keys) == ["message", "ok"] && !reply.message.contains("secret"),
              "raw native reply never reaches the browser")
        check(fake.requests.first?["type"] as? String == "ping", "check app before manual send")
        let sent = fake.requests.last ?? [:]
        check(Set(sent.keys) == ["url", "type", "source", "incognito", "method", "deadline"],
              "forward only allowlisted fields")
        check(sent["url"] as? String == "https://files.example/download.ZIP?key=a%2Bb&mode=1",
              "preserve query, strip fragment")
        check(sent["type"] as? String == "download" && sent["method"] as? String == "GET",
              "frame cannot override command or HTTP method")
        check(sent["incognito"] as? Bool == true && sent["source"] as? String == "contextMenu",
              "explicit private-window send")
        check(sent["deadline"] as? Int64 == epoch + 20000, "cap send deadline")
        let popup = FakePrism([connected, accepted])
        check(popup.handle(manual.replacing(["source": "popup"])).ok, "popup handoff")
        check(popup.requests.last?["source"] as? String == "popup", "preserve popup source")
    }

    private static func testCapture() {
        func attempt(_ input: Object = auto, _ settings: Object = baseSettings, expected: Bool, _ name: String) {
            let fake = FakePrism([["ok": true, "settings": settings], accepted])
            let result = fake.handle(input)
            let sent = fake.requests.filter { $0["type"] as? String == "download" }
            check(result.ok == expected && sent.count == (expected ? 1 : 0), name)
            if expected {
                check(fake.requests.first?["type"] as? String == "hello", "ask Prism for capture settings")
                check(sent.first?["deadline"] as? Int64 == epoch + 12000, "preserve capture deadline")
                check(sent.first?["pageUrl"] == nil && sent.first?["referrer"] == nil,
                      "page URL used locally only")
            }
        }
        attempt(expected: true, "case insensitive extension")
        attempt(auto.replacing(["url": "https://files.example/a.r03"]), expected: true, "single wildcard")
        attempt(auto.replacing(["url": "https://files.example/a.tar1"]), expected: true, "multi wildcard")
        attempt(auto.replacing(["url": "https://files.example/a.r031"]), expected: false, "anchored glob")
        attempt(auto.replacing(["url": "https://files.example/download"]), expected: true, "no-suffix download")
        attempt(auto.replacing(["url": "https://files.example/a.html"]), expected: false, "disabled extension")
        attempt(auto.replacing(["incognito": true]), expected: false, "no private capture")
        attempt(auto.replacing(["deadline": NSNull()]), expected: false, "missing deadline")
        attempt(auto.replacing(["pageUrl": "file:///secret"]), expected: false, "invalid page")
        attempt(auto.replacing(["pageUrl": "https://sub.skip.example/a"]), expected: false, "excluded page")
        for link in ["https://skip.example/a.zip", "https://a.b.skip.example/a.zip",
                     "http://images.example/private/x.zip", "https://files.example/no/a.zip"] {
            attempt(auto.replacing(["url": link]), expected: false, "excluded target \(link)")
        }
        attempt(auto.replacing(["url": "http://noskip.example/a.zip"]), expected: true, "domain boundary")
        attempt(auto, [:], expected: false, "missing settings")
        attempt(auto, baseSettings.replacing(["captureEnabled": false]), expected: false, "master switch")
        attempt(auto, baseSettings.replacing(["holdToCapture": true]), expected: false, "hold-to-capture enabled")
        attempt(auto, baseSettings.replacing(["holdToCapture": true, "bypassKey": "none"]),
                expected: true, "hold-to-capture requires a key")
        attempt(auto, baseSettings.replacing(["excludedSites": NSNull()]), expected: false, "bad exclusions")
    }

    private static func testResponses() {
        let probe = FakePrism([connected])
        let reply = probe.handle(["action": "status"])
        check(reply.ok && reply.message.contains("1.4.3"), "report live version")
        check(probe.requests.count == 1 && probe.requests.first?["type"] as? String == "ping", "read-only status")
        let down = FakePrism([offline])
        check(!down.handle(["action": "status"]).ok && down.launches == 0, "status never launches Prism")
        let start = FakePrism([offline, connected, accepted])
        check(start.handle(manual).ok && start.launches == 1 && start.requests.count == 3, "start once then retry")
        check(start.requests.compactMap { $0["type"] as? String } == ["ping", "ping", "download"],
              "retry probe, never duplicate download")
        let failed = FakePrism([offline])
        failed.launchError = .missing
        check(!failed.handle(manual).ok && failed.requests.count == 1, "failed launch stops retries")
        let denied = FakePrism([["ok": false, "error": ["code": "unauthorized"]]])
        check(!denied.handle(manual).ok && denied.launches == 0 && denied.requests.count == 1,
              "no retry on authorization failure")
        let stale = FakePrism()
        check(!stale.handle(auto.replacing(["deadline": epoch])).ok && stale.requests.isEmpty, "expired request")
        let lastMoment = FakePrism([connected])
        check(!lastMoment.handle(manual.replacing(["deadline": epoch + 100])).ok &&
              lastMoment.requests.count == 1, "no late download")
        let invalid: [Object] = [
            [:], ["ok": true], ["ok": false, "accepted": true], ["ok": true, "accepted": "true"],
            ["ok": true, "accepted": false, "reason": "browserOnly"],
            ["ok": false, "error": ["message": "secret"]]
        ]
        for response in invalid {
            let fake = FakePrism([connected, response])
            let result = fake.handle(manual)
            check(!result.ok && !result.message.contains("secret") && fake.requests.count == 2,
                  "decline, error, or missing acknowledgment")
        }
        for error in [BridgeError.missing, .unavailable, .invalidReply, .timeout] {
            let fake = FakePrism()
            fake.requestError = error
            check(!fake.handle(manual).ok && fake.launches == 0, "handle \(error)")
        }
    }

    static func main() throws {
        try testFraming()
        testFiltering()
        testManual()
        testCapture()
        testResponses()
        print("Native bridge: \(total - failed)/\(total) checks passed")
        if failed > 0 { exit(1) }
    }
}
