@testable import Prism
import PrismCore
import XCTest

/// Clearing a history: at once for the eyes, for good only when there is no way back any more.
@MainActor
final class ClearedTests: XCTestCase {
    func testUndoKeepsIt() async throws {
        let c = Cleared(), notices = Notices()
        var gone = 0
        c.clear(.watched, "x", notices, seconds: 0.2) { gone += 1 }
        XCTAssertTrue(c.hidden.contains(.watched))
        await notices.current?.button?.action()
        XCTAssertFalse(c.hidden.contains(.watched))
        try? await Task.sleep(for: .milliseconds(800))
        XCTAssertEqual(gone, 0)
    }

    func testItGoesAfterAWhile() async throws {
        let c = Cleared()
        var gone = 0
        c.clear(.sent, "x", Notices(), seconds: 0.05) { gone += 1 }
        // By the clock: a sleep in the simulator can end too early.
        let clock = ContinuousClock(), begun = clock.now
        while c.rounds == 0, clock.now - begun < .seconds(6) { try? await Task.sleep(for: .milliseconds(50)) }
        XCTAssertEqual(gone, 1)
        XCTAssertTrue(c.hidden.isEmpty)
        XCTAssertEqual(c.rounds, 1)
    }

    /// A deleted category doesn't come back for the moment before the core's list comes without it; an
    /// error or Undo brings it back.
    func testWhatIsDeletedStaysAway() async throws {
        struct No: Error {}
        let c = Cleared(), notices = Notices()
        c.clear(.category("films"), "x", notices, seconds: 0.05) {}
        c.clear(.queue("night"), "x", Notices(), seconds: 0.05) { throw No() }
        try? await Task.sleep(for: .milliseconds(800))
        XCTAssertEqual(c.hidden, [.category("films")])
        c.clear(.queue("night"), "x", notices, seconds: 5) {}
        await notices.current?.button?.action()
        XCTAssertEqual(c.hidden, [.category("films")])
        // By the clock: a sleep in the simulator can end too early.
        let clock = ContinuousClock(), begun = clock.now
        while !c.hidden.isEmpty, clock.now - begun < .seconds(6) { try? await Task.sleep(for: .milliseconds(50)) }
        XCTAssertTrue(c.hidden.isEmpty, "a backup may bring it back")
    }

    /// Prism leaves the screen: the offer is over.
    func testLeavingEndsIt() async throws {
        let c = Cleared()
        var gone = 0
        c.clear(.searches, "x", Notices(), seconds: 30) { gone += 1 }
        c.clear(.watched, "x", Notices(), seconds: 30) { gone += 1 }
        await c.finish()?.value
        XCTAssertEqual(gone, 2)
        XCTAssertNil(c.finish())
    }

    /// A tap in the last moment of the offer still counts, and what is deleted can't be chosen meanwhile.
    func testTheOfferHoldsToItsEnd() async throws {
        let c = Cleared(), notices = Notices()
        var gone = 0
        c.clear(.category("films"), "x", notices, seconds: 0.3) { gone += 1 }
        let undo = notices.current?.button?.action
        try? await Task.sleep(for: .milliseconds(400))
        await undo?()
        try? await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(gone, 0)
        XCTAssertTrue(c.hidden.isEmpty)
    }

    func testWhatIsDeletedIsNotOffered() async throws {
        let films = PrismCore.Category(id: "c6.films", name: "Films", icon: "tag", extensions: [], saveDir: nil, builtin: false, position: 1)
        let store = PrismStore.showing(items: [], categories: [films]), notices = Notices()
        XCTAssertEqual(store.openCategories.map(\.id), ["c6.films"])
        Cleared.shared.clear(.category("c6.films"), "x", notices, seconds: 5) {}
        XCTAssertTrue(store.openCategories.isEmpty)
        await notices.current?.button?.action()
        XCTAssertEqual(store.openCategories.map(\.id), ["c6.films"])
    }
}
