import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

/// Deleted files can come back for a while, and nothing gets lost by a tap.
@MainActor
final class FileBinTests: XCTestCase {
    private var deleted: [[String]] = []
    private var closed = 0

    private func file(_ name: String, size: UInt64 = 10, category: String = "video", item: String? = nil) -> LibraryFile {
        LibraryFile(
            path: "/files/" + name, name: name, folder: "", size: size, changedAt: 0, category: category, itemId: item, isFolder: false, title: nil, thumbnail: nil,
            duration: nil, icon: "file", tint: "type-other"
        )
    }

    private func bin() -> FileBin {
        let bin = FileBin()
        bin.delete = { [weak self] in self?.deleted.append($0.map(\.name)) }
        return bin
    }

    func testDeletedAndBack() async throws {
        let bin = bin()
        let turn = bin.put([file("a")], for: 0.2)
        XCTAssertEqual(bin.without([file("a"), file("b")]).map(\.name), ["b"], "every list is without it at once")
        XCTAssertEqual(deleted, [], "but it is still in the phone")
        XCTAssertTrue(bin.undo(turn))
        XCTAssertEqual(bin.without([file("a"), file("b")]).map(\.name), ["a", "b"])
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(deleted, [], "and stays there")
        XCTAssertNil(bin.finish())
        XCTAssertFalse(bin.undo(turn))
    }

    /// The viewer of pictures has it in its old place again.
    func testAPictureComesBackToItsPlace() {
        let bin = bin()
        let turn = bin.put([file("b")])
        XCTAssertEqual(bin.back.map(\.name), [])
        XCTAssertTrue(bin.undo(turn))
        XCTAssertEqual(bin.back.map(\.name), ["b"])
        let left = [file("a"), file("c")]
        XCTAssertEqual(PictureScreen.with(bin.back, at: ["/files/b": 1], left).map(\.name), ["a", "b", "c"])
        XCTAssertEqual(PictureScreen.with(bin.back, at: ["/files/b": 9], left).map(\.name), ["a", "c", "b"])
        XCTAssertEqual(PictureScreen.with(left, at: [:], left).map(\.name), ["a", "c"], "never twice")
        _ = bin.put([file("d")])
        XCTAssertEqual(bin.back.map(\.name), [], "the next deleting has nothing to bring back yet")
    }

    func testAfterAWhileItIsGone() async throws {
        let bin = bin()
        let turn = bin.put([file("a"), file("b")], for: 0.2) { self.closed += 1 }
        // A busy computer can need longer than the 0.2 s.
        for _ in 0..<50 where deleted.isEmpty { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(deleted, [["a", "b"]])
        XCTAssertEqual(closed, 1, "nobody offers Undo any more")
        XCTAssertEqual(bin.rounds, 1)
        XCTAssertTrue(bin.files.isEmpty)
        XCTAssertFalse(bin.undo(turn), "too late")
    }

    /// The first can't come back any more, the second one still can.
    func testTheNextDeletingEndsTheOneBefore() async throws {
        let bin = bin()
        let first = bin.put([file("a")], for: 5) { self.closed += 1 }
        let second = bin.put([file("b")], for: 5)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(deleted, [["a"]])
        XCTAssertEqual(closed, 1)
        XCTAssertFalse(bin.undo(first), "the old button must not bring back the new one")
        XCTAssertTrue(bin.has("/files/b"))
        XCTAssertTrue(bin.undo(second))
        XCTAssertFalse(bin.has("/files/b"))
        XCTAssertEqual(deleted, [["a"]])
    }

    /// Prism leaves the screen: it is done then and there, once.
    /// The same file downloaded again waits until the old one is really gone.
    func testSomethingNewWaitsForTheDeleting() async throws {
        let bin = FileBin()
        var gone: [String] = []
        bin.delete = { files in
            try? await Task.sleep(for: .milliseconds(200))
            gone += files.map(\.path)
        }
        await bin.settle()
        _ = bin.put([file("a")], for: 60)
        await bin.settle()
        XCTAssertEqual(gone, [file("a").path])
        XCTAssertTrue(bin.files.isEmpty)
        await bin.settle()
    }

    func testLeavingEndsIt() async throws {
        let bin = bin()
        _ = bin.put([file("a")], for: 5)
        await bin.finish()?.value
        XCTAssertEqual(deleted, [["a"]])
        XCTAssertNil(bin.finish())
        // An older timer has nothing to say about what is deleted later.
        _ = bin.put([file("b")], for: 5)
        XCTAssertNil(bin.finish(1))
        XCTAssertEqual(deleted, [["a"]])
    }

    /// While it is being deleted it doesn't come back into a list either.
    func testItStaysHiddenWhileItIsDeleted() async throws {
        let bin = FileBin()
        bin.delete = { _ in try? await Task.sleep(for: .milliseconds(300)) }
        _ = bin.put([file("a")], for: 5)
        let work = bin.finish()
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(bin.has("/files/a"))
        await work?.value
        XCTAssertFalse(bin.has("/files/a"))
    }

    func testDownloadsAndRoomAreWithoutIt() {
        let bin = bin()
        let (one, two) = (Sample.item("1", "one", status: .completed), Sample.item("2", "two", status: .completed))
        XCTAssertEqual(bin.without([one, two]).map(\.id), ["1", "2"])
        _ = bin.put([file("one", item: "1")], for: 5)
        XCTAssertEqual(bin.without([one, two]).map(\.id), ["2"])

        let all = Storage(
            free: 100, usedByPrism: 35, categories: [CategorySize(category: "video", files: 2, bytes: 30), CategorySize(category: "music", files: 1, bytes: 5)], unfinished: 0, trash: 0, cache: 0
        )
        let less = all.without([file("a", size: 10), file("b", size: 5, category: "music")])
        XCTAssertEqual(less.usedByPrism, 20)
        XCTAssertEqual(less.free, 115)
        XCTAssertEqual(less.categories, [CategorySize(category: "video", files: 1, bytes: 20)])
        // Counted twice, or bigger than what is known: never under nothing.
        XCTAssertEqual(all.without([file("a", size: 99)]).usedByPrism, 0)
    }

    /// Putting the offer away means no; the button itself doesn't.
    func testTheOffer() async throws {
        let notices = Notices()
        var (refused, back) = (0, 0)
        let id = notices.undo("Deleted", refused: { refused += 1 }) { back += 1 }
        await notices.current?.button?.action()
        notices.close(id)
        XCTAssertEqual([refused, back], [0, 1])
        notices.undo("Deleted", refused: { refused += 1 }) { back += 1 }
        notices.close(id)
        XCTAssertNotNil(notices.current, "the older one can't close it")
        notices.putAway()
        XCTAssertNil(notices.current)
        XCTAssertEqual([refused, back], [1, 1])
    }
}
