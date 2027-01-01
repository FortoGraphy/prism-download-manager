import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

@MainActor
final class TubeTests: XCTestCase {
    private func video(_ id: String) -> TubeItem {
        .video(TubeVideo(
            id: id, title: id, channel: nil, thumbnail: TubePicture(small: "", large: ""), duration: 60, views: nil, viewsText: nil, publishedAt: nil, publishedText: nil,
            kind: .video, startsAt: nil, badges: [], description: nil
        ))
    }

    /// YouTube repeats rows on further pages; twice in a list they would break it.
    func testRowsOfFurtherPagesComeOnce() async throws {
        let pager = TubePager(items: [video("a"), video("b"), video("a")], next: "1") { _ in TubeList(items: [self.video("b"), self.video("c")], next: nil) }
        XCTAssertEqual(pager.items.map(\.key), ["v.a", "v.b"])
        await pager.more()
        XCTAssertEqual(pager.items.map(\.key), ["v.a", "v.b", "v.c"])
        XCTAssertNil(pager.next)
    }

    /// Pages with nothing new are passed over, but not for ever.
    func testPagesWithNothingNew() async throws {
        var asked = 0
        let pager = TubePager(items: [video("a")], next: "0") { _ in
            asked += 1
            return TubeList(items: [self.video("a")], next: "\(asked)")
        }
        await pager.more()
        XCTAssertEqual(asked, 3)
        XCTAssertFalse(pager.loading)
        XCTAssertNil(pager.next, "the wheel under the list would turn for ever")
        // The same page again would never end.
        let round = TubePager(items: [], next: "x") { _ in TubeList(items: [], next: "x") }
        await round.more()
        XCTAssertNil(round.next)
    }

    func testAnErrorCanBeTriedAgain() async throws {
        var broken = true
        let pager = TubePager(items: [video("a")], next: "1") { _ in
            if broken { throw Problem("no") }
            return TubeList(items: [self.video("b")], next: nil)
        }
        await pager.more()
        XCTAssertNotNil(pager.problem)
        XCTAssertEqual(pager.next, "1")
        broken = false
        await pager.more()
        XCTAssertNil(pager.problem)
        XCTAssertEqual(pager.items.count, 2)
    }

    func testPartsToSkip() {
        func part(_ a: Double, _ b: Double, _ action: TubeSponsorAction = .skip) -> TubeSponsorPart { TubeSponsorPart(start: a, end: b, category: .sponsor, action: action) }
        let skips = TubeDesk.skips([part(50, 60), part(10, 20), part(15, 30), part(70, 70.2), part(80, 90, .mute), part(5, 5, .point)])
        XCTAssertEqual(skips.map(\.start), [10, 50])
        XCTAssertEqual(skips.map(\.end), [30, 60])
    }

    func testTimesInADescription() {
        let text = "0:00 Start\n4:05 Middle\n1:02:03 End, not 12:75 or 1:2:3:4"
        XCTAssertEqual(TubeMoreText.times(in: text).map(\.1), [0, 245, 3723])
        let linked = TubeMoreText.linked("Čau 4:05 https://example.com", times: true)
        XCTAssertEqual(linked.runs.compactMap(\.link).map(\.absoluteString), ["prism-time://245", "https://example.com"])
    }

    /// Going back from a page takes the ones over it along.
    func testPlaces() {
        let desk = TubeDesk()
        desk.open(.subscriptions)
        desk.open(.subscriptions)
        desk.open(.channel(id: "c", name: "C"))
        desk.open(.account)
        XCTAssertEqual(desk.places.count, 3)
        desk.binding(1).wrappedValue = nil
        XCTAssertEqual(desk.places, [.subscriptions])
        XCTAssertNil(desk.binding(1).wrappedValue)
    }

    func testWhatToGoOnWith() {
        func seen(_ id: String, _ position: UInt32, _ watched: Bool = false, music: Bool = false) -> TubeWatched {
            TubeWatched(video: TubeStored(id: id, title: id, channelId: nil, channelName: nil, duration: 600, thumbnail: "", music: music), position: position, watched: watched, watchedAt: 0)
        }
        let list = TubeDesk.unfinished([seen("a", 100), seen("b", 5), seen("c", 590, true), seen("d", 100, music: true), seen("e", 15)])
        XCTAssertEqual(list.map(\.video.id), ["a", "e"])
    }
}
