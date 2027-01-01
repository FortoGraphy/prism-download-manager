import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

@MainActor
final class FilesTests: XCTestCase {
    private func file(_ name: String, size: UInt64 = 1, at: Int64 = 0, category: String = "video", item: String? = nil, folder: Bool = false) -> LibraryFile {
        LibraryFile(
            path: "/files/" + name, name: name, folder: "", size: size, changedAt: at, category: category, itemId: item, isFolder: folder, title: nil, thumbnail: nil,
            duration: nil, icon: "file", tint: "type-other"
        )
    }

    func testLens() {
        let all = [file("Přílet 10.mp4", size: 5, at: 1), file("přílet 2.mp4", size: 9, at: 3), file("list.pdf", size: 7, at: 2, category: "documents")]
        var lens = FilesLens()
        XCTAssertEqual(lens.shown(all).map(\.size), [9, 7, 5])
        lens.sort = .largest
        XCTAssertEqual(lens.shown(all).map(\.size), [9, 7, 5])
        // Numbers in names count as numbers.
        lens.sort = .name
        XCTAssertEqual(lens.shown(all).map(\.name), ["list.pdf", "přílet 2.mp4", "Přílet 10.mp4"])
        lens.search = "PRILET 2"
        XCTAssertEqual(lens.shown(all).map(\.name), ["přílet 2.mp4"])
        lens.search = ""
        lens.category = "documents"
        XCTAssertEqual(lens.shown(all).map(\.name), ["list.pdf"])
    }

    /// The start keeps its first files when a page of one kind narrows the list.
    func testAPageOfOneKindLeavesTheStart() {
        var film = file("a.mp4", at: 1)
        film.tint = "type-video"
        let all = [film, file("b.bin", at: 2)]
        var lens = FilesLens()
        lens.kind = "type-video"
        XCTAssertEqual(lens.pages(all).page.map(\.name), ["a.mp4"])
        XCTAssertEqual(lens.pages(all).top.map(\.name), ["b.bin", "a.mp4"])
    }

    /// A selection can hold the same path twice; that once ended the app.
    func testTheSameFileDeletedTwice() {
        let gone = [String: String?].gone(["/files/a.mp4", "/files/b.mp4", "/files/a.mp4"])
        XCTAssertEqual(gone.keys.sorted(), ["/files/a.mp4", "/files/b.mp4"])
        XCTAssertTrue(gone.values.allSatisfy { $0 == nil })
    }

    func testAMenuIsShort() {
        let all = FileAct.of([file("a.mp4", item: "1")], extractable: false)
        XCTAssertEqual(FileAct.first(all), [.share, .send, .photos, .rename, .delete])
        XCTAssertEqual(FileAct.first([.share, .delete]), [.share, .delete])
    }

    func testActions() {
        let video = file("a.mp4", item: "1"), picture = file("b.jpg"), folder = file("Series", folder: true)
        XCTAssertEqual(FileAct.of([video], extractable: false), [.share, .send, .photos, .convert, .shrink, .zip, .rename, .move, .download, .delete])
        // A film and a picture have no format in common.
        XCTAssertEqual(FileAct.of([video, picture], extractable: false), [.share, .send, .photos, .zip, .move, .delete])
        XCTAssertFalse(FileAct.of([folder], extractable: false).contains(.convert))
        XCTAssertFalse(FileAct.of([folder], extractable: false).contains(.photos))
        XCTAssertTrue(FileAct.of([file("a.zip", item: "2")], extractable: true).contains(.extract))
        XCTAssertEqual(FileAct.of([], extractable: false), [])
    }

    func testUnfinishedOnesAreNotShownInAFolder() {
        for n in [".hidden", "a.zip.prismpart", "a.mp4.prismpart.d", "clip (0.04-1.04).prismtmp.gif", "Film.mp4.PrismTmp.mp4", "f.mp4.prismmeta.txt"] { XCTAssertTrue(coming(n), n) }
        for n in ["a.zip", "party.mp4", "prismtmp.gif", "partition.txt"] { XCTAssertFalse(coming(n), n) }
    }
}
