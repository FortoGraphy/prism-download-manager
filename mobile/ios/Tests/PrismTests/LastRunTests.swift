import Foundation
@testable import Prism
import XCTest

/// What Diagnostics says about a run that ended badly, from the three files it left.
@MainActor
final class LastRunTests: XCTestCase {
    private let build = "0.1.0 20261225.1143"
    private func steps(_ place: String = "front", build: String? = nil) -> String {
        "\(build ?? self.build)\n\(place)\nPrism begins at 0x100f00000\n11:20:01.100 start\n11:20:04.200 screen: files > player\n11:20:04.300 player: opens a file\n"
    }

    private func story(_ steps: String, fault: String = "", words: String = "", outside: Bool = true) -> String? {
        LastRun.story(steps: steps, fault: fault, words: words, build: build, outside: outside)
    }

    func testACrash() throws {
        let fault = "signal 11, the main thread\nstack used, KB: 1016\n0   Prism   0x0000000100f1a2b4 $s5Prism + 312\n"
        let text = try XCTUnwrap(story(steps(), fault: fault))
        XCTAssertEqual(text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init), [
            "Prism 0.1.0 20261225.1143, on the screen", "Prism begins at 0x100f00000", "signal 11, the main thread", "stack used, KB: 1016",
            "0   Prism   0x0000000100f1a2b4 $s5Prism + 312", "", "Last steps:", "11:20:01.100 start", "11:20:04.200 screen: files > player", "11:20:04.300 player: opens a file",
        ])
        XCTAssertNotNil(story(steps("behind"), fault: fault), "in the background too")
        XCTAssertNotNil(story(steps(build: "0.1.0 1"), fault: fault), "also one of the version before")
    }

    func testAnEndFromOutside() throws {
        XCTAssertTrue(try XCTUnwrap(story(steps())).contains("The system ended it without a word"))
        let words = "Swift/ContiguousArrayBuffer.swift:691: Fatal error: Index out of range\n"
        XCTAssertTrue(try XCTUnwrap(story(steps("behind"), words: words)).contains("Index out of range"), "a crash, though nothing could write down where")
        XCTAssertNil(story(steps("behind")), "asleep, or closed by the user: as it should be")
        XCTAssertNil(story(steps(build: "0.1.0 1")), "an update")
        XCTAssertNil(story(steps(), outside: false), "the simulator")
        XCTAssertNil(story(""), "the first start")
        XCTAssertNil(story("0.1.0\nfront"), "half a file")
    }

    /// Whatever the system writes into the reason, no name or address gets into Diagnostics.
    func testNoAddresses() throws {
        let fault = """
        exception NSInvalidArgumentException: data parameter is nil for https://example.com/watch?v=abc&t=1, file /private/var/mobile/Containers/Data/Application/1-2/Documents/Moje fotky.zip
        signal 06, another thread
        """
        let words = "2026-12-25 Prism[1] https://tajne.example.org\nSwift/ContiguousArrayBuffer.swift:600: Fatal error: Index out of range\nPrism/A.swift:3: Fatal error: no file \"Moje video.mp4\" in `magnet:?xt=urn:btih:1`\n"
        let text = try XCTUnwrap(story(steps(), fault: fault, words: words))
        for secret in ["example", "watch", "Moje", "fotky", "video.mp4", "btih", "mobile/Containers"] { XCTAssertFalse(text.contains(secret), "\(secret) in:\n\(text)") }
        for fact in ["NSInvalidArgumentException", "data parameter is nil", "signal 06", "ContiguousArrayBuffer.swift:600: Fatal error: Index out of range", "player: opens a file"] {
            XCTAssertTrue(text.contains(fact), "\(fact) isn't in:\n\(text)")
        }
    }

    /// Steps really land on the disk, and only the last ones.
    func testStepsAreWritten() throws {
        LastRun.begin()
        for n in 1...40 { LastRun.step("step \(n)") }
        LastRun.front(true)
        let file = Folders.data.appendingPathComponent("Run/steps.txt")
        let lines = try String(contentsOf: file, encoding: .utf8).split(separator: "\n").map(String.init)
        XCTAssertEqual(lines[1], "front")
        XCTAssertEqual(lines.count, 3 + 24)
        XCTAssertTrue(lines.last?.hasSuffix("step 40") ?? false)
        LastRun.front(false)
        XCTAssertEqual(try String(contentsOf: file, encoding: .utf8).split(separator: "\n")[1], "behind")
    }
}
