import PrismCore
import XCTest
@testable import Prism

/// The site grabber: leaving its page while it searches must not leave it searching for ever.
@MainActor
final class GrabTests: XCTestCase {
    func testStopIsOverAtOnce() async throws {
        let form = GrabForm()
        let store = PrismStore.showing(items: [])
        form.stop(store)
        XCTAssertFalse(form.running)
        // Without a core it can't begin, and says so instead of a bar that moves.
        form.url = "example.com"
        let search = Task { await form.start(store) }
        while !form.running, form.problem == nil { await Task.yield() }
        form.stop(store)
        XCTAssertFalse(form.running)
        await search.value
        XCTAssertFalse(form.running)
    }
}
