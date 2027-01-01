import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

/// The window over a video from which a GIF is made.
@MainActor
final class PartPickerTests: XCTestCase {
    private func part(_ length: Double, _ start: Double? = nil, _ end: Double? = nil) -> ClipPart {
        var p = ClipPart(of: length, longest: 60)
        if let end { p.move(.end, to: end) }
        if let start { p.move(.start, to: start) }
        if let end { p.move(.end, to: end) }
        return p
    }

    private func check(_ p: ClipPart, _ start: Double, _ end: Double, _ why: String = "", line: UInt = #line) {
        XCTAssertEqual(p.start, start, accuracy: 1e-9, why, line: line)
        XCTAssertEqual(p.end, end, accuracy: 1e-9, why, line: line)
    }

    func testHowItBegins() {
        check(part(30), 0, 30, "a short video: all of it")
        check(part(60), 0, 60)
        check(part(12.7), 0, 12.7, "to its real end")
        check(part(60.4), 0, 10, "a longer one: its first ten seconds")
        check(part(10800), 0, 10)
    }

    func testAHandleStopsBeforeTheOther() {
        var p = part(30, 5, 12)
        p.move(.start, to: 25)
        check(p, 11, 12, "a second is left")
        p.move(.start, to: -4)
        check(p, 0, 12)
        p.move(.start, to: 5)
        p.move(.end, to: 1)
        check(p, 5, 6)
        p.move(.end, to: 500)
        check(p, 5, 30, "the end of the video")
    }

    func testOverAMinuteTheOtherOneIsPulled() {
        var p = part(600, 100, 120)
        p.move(.end, to: 160)
        check(p, 100, 160)
        XCTAssertTrue(p.isFull)
        p.move(.end, to: 190)
        check(p, 130, 190, "the start is pulled along")
        p.move(.start, to: 20)
        check(p, 20, 80, "and the end the other way")
        p.move(.start, to: 21)
        check(p, 21, 80)
        XCTAssertFalse(p.isFull)
        // The end of the video isn't at a whole second: still never more than a minute.
        p = part(130.6)
        p.move(.end, to: 999)
        check(p, 71, 130.6)
        XCTAssertTrue(p.isFull)
        XCTAssertFalse(part(60).isFull, "there is no more of it, so nothing is said")
    }

    func testTheWholeWindow() {
        var p = part(600, 100, 120)
        p.move(.whole, to: 300)
        check(p, 300, 320)
        p.move(.whole, to: -50)
        check(p, 0, 20)
        p.move(.whole, to: 9999)
        check(p, 580, 600)
        // A piece of a second at the end isn't lost for good.
        p = part(12.7, 9, 12.7)
        check(p, 9, 12.7)
        p.move(.whole, to: 3)
        check(p, 3, 7)
        p.move(.whole, to: 50)
        check(p, 9, 12.7)
        // And the shortest one stays a second long.
        p = part(12.2, 5, 6)
        p.move(.whole, to: 50)
        check(p, 11, 12)
        p = part(30)
        p.move(.whole, to: 8)
        check(p, 0, 30, "all of it has nowhere to go")
    }

    func testRounding() {
        var p = part(40, 3.4, 9.6)
        check(p, 3, 10)
        p.move(.end, to: 9.5)
        check(p, 3, 10)
        p.move(.end, to: 9.49)
        check(p, 3, 9)
        p = part(12.2)
        p.move(.end, to: 12.05)
        check(p, 0, 12)
        p.move(.end, to: 12.15)
        check(p, 0, 12.2, "the nearer one: the end")
        p.move(.start, to: .nan)
        p.move(.end, to: .infinity)
        check(p, 0, 12.2, "nonsense changes nothing")
    }

    func testStepsOfASecond() {
        var p = part(12.7)
        p.step(.end, -1)
        check(p, 0, 12)
        p.step(.end, 1)
        check(p, 0, 12.7)
        XCTAssertFalse(p.can(.end, 1))
        XCTAssertFalse(p.can(.start, -1))
        XCTAssertFalse(p.can(.whole, 1))
        XCTAssertTrue(p.can(.start, 1))
        p = part(12.2)
        p.step(.end, -1)
        check(p, 0, 11, "12.2 and 12 look the same, so it isn't a step")
        p.step(.end, 1)
        p.step(.end, 1)
        check(p, 0, 12.2)
        // Up to the other handle and no further.
        p = part(30, 5, 8)
        for _ in 0..<9 { p.step(.start, 1) }
        check(p, 7, 8)
        XCTAssertFalse(p.can(.start, 1))
    }

    /// Three hours over the width of a phone: a point is 35 seconds, a step still one.
    func testAFilmOfThreeHours() {
        var p = part(10800)
        p.move(.whole, to: 5025.3)
        check(p, 5025, 5035)
        p.step(.whole, 1)
        check(p, 5026, 5036)
        p.move(.end, to: 5036 + 35)
        check(p, 5026, 5071)
        p.move(.end, to: 5036 + 70)
        check(p, 5046, 5106)
        for _ in 0..<100 { p.step(.end, 1) }
        check(p, 5146, 5206, "held at the limit the window goes on")
        p.move(.whole, to: 10800)
        check(p, 10740, 10800)
        XCTAssertEqual(p.from, "2:59:00")
        XCTAssertEqual(p.to, "3:00:00")
    }

    func testAVideoShorterThanASecond() {
        var p = part(0.6)
        p.move(.start, to: 1)
        p.move(.end, to: 0)
        p.step(.whole, 1)
        check(p, 0, 0.6)
        XCTAssertFalse(p.can(.start, 1))
    }

    /// One video has the picker; of several each must be short enough by itself, as on the PC.
    func testGIFOfSeveral() {
        func file(_ length: Double?) -> MediaFile {
            MediaFile(path: "/v.mp4", name: "v.mp4", size: 1, kind: .video, width: 640, height: 360, duration: length, targets: ["webm", "gif"], problem: nil, json: "")
        }
        XCTAssertEqual(ConvertPanel.targets([file(7200)], longest: 60), ["webm", "gif"])
        XCTAssertEqual(ConvertPanel.targets([file(nil)], longest: 60), ["webm", "gif"])
        XCTAssertEqual(ConvertPanel.targets([file(20), file(60)], longest: 60), ["webm", "gif"])
        XCTAssertEqual(ConvertPanel.targets([file(20), file(61)], longest: 60), ["webm"])
        XCTAssertEqual(ConvertPanel.targets([file(20), file(nil)], longest: 60), ["webm"], "nobody knows how long it is")
        XCTAssertEqual(ConvertPanel.targets([file(0), file(20)], longest: 60), ["webm"])
        XCTAssertTrue(ConvertPanel.targets([], longest: 60).isEmpty)
    }

    func testTheLineAgreesWithItself() {
        Language.shared.use("en")
        XCTAssertEqual(part(600, 12, 20).text, "0:12 – 0:20 · 8 s")
        XCTAssertEqual(part(12.7, 11, 12.7).text, "0:11 – 0:13 · 2 s")
        XCTAssertEqual(part(60).text, "0:00 – 1:00 · 1 min")
        XCTAssertEqual(part(0.4).text, "0:00 – 0:00 · 1 s")
    }

    private func check(_ w: ClipPart.Window, _ from: CGFloat, _ to: CGFloat, _ why: String = "", line: UInt = #line) {
        XCTAssertEqual(w.from, from, accuracy: 0.01, why, line: line)
        XCTAssertEqual(w.to, to, accuracy: 0.01, why, line: line)
    }

    func testTheWindowOnTheStrip() {
        check(part(100, 20, 60).window(on: 300), 60, 180, "a short video: true to the strip")
        // All of a short one fills it, and there is nowhere to go.
        check(part(30).window(on: 300), 0, 300)
        XCTAssertFalse(part(30).moves)
        // Ten seconds of three hours: wide enough for a finger, and from edge to edge still.
        var p = part(10800)
        XCTAssertTrue(p.moves)
        check(p.window(on: 300), 0, 41.5)
        p.move(.whole, to: 10800)
        check(p.window(on: 300), 258.5, 300)
        // On a strip that has no room for that it is never wider than the strip.
        check(part(600, 100, 160).window(on: 80), 0, 80)
    }

    /// The length is seen, however long the film is.
    func testALongerPartIsWider() {
        for length in [70.0, 170, 600, 1200, 7200, 40000] {
            var before: CGFloat = 0
            for seconds in 1...60 {
                let now = part(length, 5, 5 + Double(seconds)).window(on: 330), wide = now.to - now.from
                XCTAssertGreaterThanOrEqual(wide, before + 1.49, "\(seconds) s of \(length)")
                XCTAssertGreaterThanOrEqual(wide, 27.99)
                before = wide
            }
        }
        let minute = part(7200, 0, 60).window(on: 330)
        XCTAssertEqual(minute.to - minute.from, 116.5, accuracy: 0.01)
    }

    /// The held edge is under the finger and the other one stays, in every film and both ways.
    func testAHeldHandleIsUnderTheFinger() {
        for length in [40.0, 100, 600, 7200] {
            for at in [0.0, 0.3, 0.7] {
                let first = (length * at).rounded(), p = part(length, first, first + 10), old = p.window(on: 330)
                for by in stride(from: -200.0, through: 200, by: 7) {
                    let end = p.held(.end, by: by, on: 330), start = p.held(.start, by: by, on: 330)
                    let why = "\(by) in \(length) from \(first)"
                    // Short of every limit.
                    let (e, s) = (end.part.end - end.part.start, start.part.end - start.part.start)
                    if e > 1, e < 60, end.window.to < 329.9, end.part.end < length { check(end.window, old.from, old.to + by, why) }
                    if s > 1, s < 60, start.window.from > 0.1, start.part.start > 0 { check(start.window, old.from + by, old.to, why) }
                    for x in [end, start] {
                        XCTAssertLessThanOrEqual(x.part.end - x.part.start, 60, why)
                        XCTAssertGreaterThanOrEqual(x.part.end - x.part.start, 1, why)
                        XCTAssertGreaterThanOrEqual(x.window.from, -0.01, why)
                        XCTAssertLessThanOrEqual(x.window.to, 330.01, why)
                        XCTAssertGreaterThanOrEqual(x.window.to - x.window.from, 27.99, why)
                    }
                }
            }
        }
    }

    func testAHeldHandleInALongFilm() {
        let p = part(7200, 3600, 3610), old = p.window(on: 330)
        // Fifteen points are ten seconds.
        check(p.held(.end, by: 15, on: 330).part, 3600, 3620)
        check(p.held(.start, by: -15, on: 330).part, 3590, 3610)
        check(p.held(.end, by: 0, on: 330).part, 3600, 3610)
        // It stops a second before the other one.
        var x = p.held(.end, by: -100, on: 330)
        check(x.part, 3600, 3601)
        check(x.window, old.from, old.from + 28)
        x = p.held(.start, by: 100, on: 330)
        check(x.part, 3609, 3610)
        check(x.window, old.to - 28, old.to)
        // Over a minute it takes the other one along, and is under the finger still.
        x = p.held(.end, by: 90, on: 330)
        check(x.part, 3610, 3670)
        check(x.window, old.to + 90 - 116.5, old.to + 90)
        x = p.held(.start, by: -90, on: 330)
        check(x.part, 3540, 3600)
        check(x.window, old.from - 90, old.from - 90 + 116.5)
        // Pushed and brought back it is as it was.
        check(p.held(.end, by: 0, on: 330).window, old.from, old.to)
    }

    func testAHeldHandleAtTheEndsOfTheFilm() {
        // At the edge of the strip the handle stays, the time goes on and the window grows the other way.
        var p = part(7200, 7150, 7160)
        var x = p.held(.end, by: 30, on: 330)
        check(x.part, 7150, 7180)
        check(x.window, 330 - 71.5, 330)
        x = p.held(.end, by: 500, on: 330)
        check(x.part, 7150, 7200, "the end of the film")
        check(x.window, 330 - 101.5, 330)
        p = part(7200, 40, 50)
        x = p.held(.start, by: -30, on: 330)
        check(x.part, 20, 50)
        check(x.window, 0, 71.5)
        x = p.held(.start, by: -500, on: 330)
        check(x.part, 0, 50)
        // The end isn't at a whole second, and the shortest one is that much longer.
        p = part(12.7, 3, 12.7)
        x = p.held(.start, by: 500, on: 330)
        check(x.part, 11, 12.7)
        x = p.held(.end, by: 500, on: 330)
        check(x.part, 3, 12.7)
        check(x.window, 330 * 3 / 12.7, 330)
    }

    func testTheHeldWindow() {
        let p = part(7200, 3600, 3610), old = p.window(on: 330)
        var x = p.held(.whole, by: 50, on: 330)
        XCTAssertGreaterThan(x.part.start, 4800)
        XCTAssertEqual(x.part.end - x.part.start, 10)
        check(x.window, old.from + 50, old.to + 50)
        check(x.part.window(on: 330), old.from + 50, old.to + 50, "it has nowhere to glide")
        x = p.held(.whole, by: 900, on: 330)
        check(x.part, 7190, 7200)
        check(x.window, 330 - 41.5, 330)
        x = p.held(.whole, by: -900, on: 330)
        check(x.part, 0, 10)
        check(part(30).held(.whole, by: 80, on: 330).part, 0, 30, "all of it has nowhere to go")
        // Brought to a finger beside it: its middle is there.
        x = p.brought(to: 60, on: 330)
        check(x.window, 60 - 20.75, 60 + 20.75)
        XCTAssertEqual(x.part.end - x.part.start, 10)
        check(p.brought(to: -10, on: 330).part, 0, 10)
        check(p.brought(to: 340, on: 330).part, 7190, 7200)
        check(part(100, 20, 60).brought(to: 150, on: 300).part, 30, 70)
    }

    func testWhatAFingerTakes() {
        XCTAssertEqual(ClipPart.grip(at: 90, 100, 200), .start)
        XCTAssertEqual(ClipPart.grip(at: 120, 100, 200), .start)
        XCTAssertEqual(ClipPart.grip(at: 150, 100, 200), .whole)
        XCTAssertEqual(ClipPart.grip(at: 180, 100, 200), .end)
        XCTAssertEqual(ClipPart.grip(at: 243, 100, 200), .end)
        XCTAssertNil(ClipPart.grip(at: 50, 100, 200))
        XCTAssertNil(ClipPart.grip(at: 250, 100, 200))
        // The inside of a narrow one is all for moving it.
        for x in stride(from: 101.0, through: 127, by: 1) { XCTAssertEqual(ClipPart.grip(at: x, 100, 128), .whole, "\(x)") }
        XCTAssertEqual(ClipPart.grip(at: 99, 100, 128), .start)
        XCTAssertEqual(ClipPart.grip(at: 129, 100, 128), .end)
        // However wide it is, 44 points are left there.
        for b in stride(from: 144.0, through: 400, by: 4) {
            let inside = stride(from: 100.0, through: b, by: 0.5).filter { ClipPart.grip(at: $0, 100, b) == .whole }
            XCTAssertGreaterThanOrEqual(Double(inside.count) / 2, 43.5, "\(b)")
        }
    }

    /// The app was ended while the panel was open: opened again for the same video, the part is there.
    func testAKeptPart() {
        let name = "a | b.mp4"
        func again(_ kept: String, _ length: Double, _ name: String) -> ClipPart {
            var p = part(length)
            p.take(kept, for: name)
            return p
        }
        let kept = part(7200, 3600, 3644).kept(for: name)
        check(again(kept, 7200, name), 3600, 3644)
        check(again(kept, 7100, name), 0, 10, "another video of that name")
        check(again(kept, 7200, "b.mp4"), 0, 10)
        check(again("", 7200, name), 0, 10)
        check(again("\(name)|7200.0|x|9", 7200, name), 0, 10)
        check(again("\(name)|7200.0|nan|inf", 7200, name), 0, 10)
        check(again(part(12.7, 9, 12.7).kept(for: name), 12.7, name), 9, 12.7)
        check(again("\(name)|7200.0|500|9000", 7200, name), 7140, 7200, "never out of its limits")
    }
}
