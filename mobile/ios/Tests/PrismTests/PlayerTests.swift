import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

@MainActor
final class PlayerTests: XCTestCase {
    func testTheTitleFollowsTheFile() {
        XCTAssertEqual(Player.title("a.mp4", was: "/x/a.mp4", now: "/x/Trip.mp4"), "Trip.mp4")
        XCTAssertEqual(Player.title("From the web", was: "/x/a.mp4", now: "/x/My v1.2.mp4"), "My v1.2")
        XCTAssertEqual(Player.title("From the web", was: "/x/a.mp4", now: "/y/a.mp4"), "From the web", "only moved")
    }

    /// A film that runs and isn't seen gets help after a while, each time another one, and not for ever.
    func testAFilmThatIsOnlyHeard() {
        let now = Date()
        var watch = PictureWatch()
        func look(_ t: Double, runs: Bool = true, ready: Bool = false) -> PictureWatch.Step { watch.look(runs: runs, ready: ready, now: now.addingTimeInterval(t)) }
        XCTAssertEqual(look(0), .wait)
        XCTAssertEqual(look(0.6), .wait)
        XCTAssertEqual(look(0.7, runs: false), .wait, "it waits for data: the time begins again")
        XCTAssertEqual(look(1), .wait)
        XCTAssertEqual(look(1.7), .wait)
        XCTAssertEqual(look(1.9), .help(1))
        XCTAssertEqual(look(2.1), .wait, "that help has its time too")
        XCTAssertEqual(look(2.8), .help(2))
        XCTAssertEqual(look(3), .wait)
        XCTAssertEqual(look(3.1, ready: true), .seen)
        XCTAssertEqual(look(4), .wait)
        XCTAssertEqual(look(5), .help(3))
        XCTAssertEqual(look(6), .help(4))
        for n in 7..<40 { XCTAssertEqual(look(Double(n)), .wait) }
    }

    /// The one picture is where it belongs: a page has it before the small player, a page that slides
    /// away doesn't take it back, and what is left on the screen gets it again.
    func testThePictureGoesWhereItBelongs() async throws {
        let surface = PlayerSurface()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 800))
        let small = SurfaceView.Holder(surface, rank: 0, fills: true)
        let page = SurfaceView.Holder(surface, rank: 1, fills: false)
        window.addSubview(small)
        XCTAssertTrue(surface.superview === small)
        XCTAssertTrue(surface.fills)
        window.addSubview(page)
        XCTAssertTrue(surface.superview === page)
        XCTAssertFalse(surface.fills)
        // The small player comes back while the page still slides away.
        small.removeFromSuperview()
        window.addSubview(small)
        surface.settle()
        XCTAssertTrue(surface.superview === page)
        page.removeFromSuperview()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(surface.superview === small)
        XCTAssertTrue(surface.fills)
    }

    func testCues() {
        let list = CueList([Cue(startMs: 5000, endMs: 6000, text: "b"), Cue(startMs: 1000, endMs: 5500, text: "a")])
        XCTAssertNil(list.text(at: 0.9))
        XCTAssertEqual(list.text(at: 1), "a")
        XCTAssertEqual(list.text(at: 5.2), "a\nb")
        XCTAssertEqual(list.text(at: 5.7), "b")
        XCTAssertNil(list.text(at: 6))
        XCTAssertNil(list.text(at: .nan))
    }

    func testPositions() {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".json")
        defer { try? FileManager.default.removeItem(at: url) }
        let marks = Positions(url)
        let film = Positions.key("/a/film.mp4", size: 5)
        // The same file under another path of the app after an update.
        XCTAssertEqual(film, Positions.key("/b/film.mp4", size: 5))
        marks.save(film, at: 300, length: 3600)
        XCTAssertEqual(marks.mark(film)?.at, 300)
        // Nearly at the end: next time it starts again.
        marks.save(film, at: 3580, length: 3600)
        XCTAssertNil(marks.mark(film))
        // A song always starts from the beginning.
        marks.save("song", at: 100, length: 200)
        XCTAssertNil(marks.mark("song"))
        marks.save(film, at: .nan, length: 3600)
        XCTAssertNil(marks.mark(film))
    }

    private struct Song: Identifiable, Equatable { var id: String }

    /// "Play after this one" comes right after it, also when it is in the queue already.
    func testPlayingNext() {
        let list = ["a", "b", "c", "d"].map(Song.init)
        XCTAssertEqual(Player.placed(Song(id: "x"), after: "b", in: list)?.map(\.id), ["a", "b", "x", "c", "d"])
        XCTAssertEqual(Player.placed(Song(id: "d"), after: "b", in: list)?.map(\.id), ["a", "b", "d", "c"])
        XCTAssertEqual(Player.placed(Song(id: "a"), after: "b", in: list)?.map(\.id), ["b", "a", "c", "d"])
        XCTAssertNil(Player.placed(Song(id: "b"), after: "b", in: list), "it plays now")
    }

    func testUnplayable() {
        XCTAssertEqual(Player.unplayable("/a/film.MKV").convert, "mp4")
        XCTAssertEqual(Player.unplayable("/a/song.opus").convert, "m4a")
    }
}
