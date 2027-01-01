import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

final class SendTests: XCTestCase {
    /// One update comes for every piece of a transfer. Shown one after another they went on for a minute
    /// after the files were here, and the next device's question waited behind them.
    @MainActor func testOnlyTheNewestOfATransferIsShown() async throws {
        func transfer(_ id: String, _ done: UInt64, over: Bool = false) -> Event {
            .send(update: .transfer(transfer: Transfer(
                id: id, incoming: true, device: "PC", deviceKind: .computer, state: over ? .done : .sending, over: over, files: [], fileCount: 2, total: 8000,
                done: done, speed: 0, problem: nil, startedAt: 0, text: nil
            )))
        }
        let pipe = EventPipe()
        var got: [Event] = [], times = 0
        for i in 1...500 { pipe.onEvent(event: transfer("a", UInt64(i))) }
        pipe.onEvent(event: .send(update: .requestClosed(id: "r")))
        for i in 501...900 { pipe.onEvent(event: transfer("a", UInt64(i))) }
        pipe.onEvent(event: transfer("b", 1))
        pipe.onEvent(event: transfer("a", 8000, over: true))
        pipe.connect { events, _ in got += events; times += 1 }
        let start = ContinuousClock.now
        while got.isEmpty, ContinuousClock.now - start < .seconds(3) { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(got, [transfer("a", 900), .send(update: .requestClosed(id: "r")), transfer("b", 1), transfer("a", 8000, over: true)])
        // While it runs: at the pace of downloads, and the end at once.
        got = []
        times = 0
        for i in 1...300 {
            pipe.onEvent(event: transfer("c", UInt64(i)))
            try await Task.sleep(for: .milliseconds(1))
        }
        XCTAssertLessThan(times, 12)
        pipe.onEvent(event: transfer("c", 8000, over: true))
        try await Task.sleep(for: .milliseconds(60))
        XCTAssertEqual(got.last, transfer("c", 8000, over: true))
    }

    /// What stands in another device's Bonjour record is a stranger's word.
    func testOnlyHomeAddressesAreTried() {
        for good in ["192.168.1.20", "192.168.1.20:53318", "10.0.0.7", "172.16.4.1", "172.31.255.255", "169.254.3.3"] { XCTAssertTrue(SendNearby.isHome(good), good) }
        for bad in ["8.8.8.8", "172.32.0.1", "192.169.1.1", "127.0.0.1", "192.168.1", "192.168.1.300", "192.168.1.20:80", "192.168.1.20:99999", "192.168.1.20:1:2", "home.example", "", "192.168.1.20/x"] {
            XCTAssertFalse(SendNearby.isHome(bad), bad)
        }
    }

    /// A download of the user's is never deleted after it was sent; a copy of another app's file is.
    func testOnlyCopiesGoAfterwards() throws {
        let files = FileManager.default
        let mine = files.temporaryDirectory.appendingPathComponent("send-\(UUID().uuidString).txt")
        let dir = Folders.shared.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try files.createDirectory(at: dir, withIntermediateDirectories: true)
        let copy = dir.appendingPathComponent("a.txt")
        try Data("a".utf8).write(to: mine)
        try Data("b".utf8).write(to: copy)
        defer { try? files.removeItem(at: mine) }
        let held = SendFiles.here([mine, copy])
        held.release()
        held.release()
        XCTAssertTrue(files.fileExists(atPath: mine.path))
        XCTAssertFalse(files.fileExists(atPath: dir.path))
    }
}

final class RadarTests: XCTestCase {
    /// The light begins at the top and goes with the clock, once in four seconds.
    func testWhenTheLightComesOverADevice() {
        let start = Date(timeIntervalSince1970: 1000)
        func wait(_ angle: Double, _ after: Double) -> Double { Radar.wait(for: angle, since: start, now: start.addingTimeInterval(after)) }
        XCTAssertEqual(wait(-90, 0), 0, accuracy: 0.001)
        XCTAssertEqual(wait(0, 0), 1, accuracy: 0.001)
        XCTAssertEqual(wait(90, 0), 2, accuracy: 0.001)
        XCTAssertEqual(wait(-180, 0), 3, accuracy: 0.001)
        XCTAssertEqual(wait(174, 0), wait(-186, 0), accuracy: 0.001)
        // It has just gone by: the next time around.
        XCTAssertEqual(wait(0, 1.5), 3.5, accuracy: 0.001)
        XCTAssertEqual(wait(0, 101.5), 3.5, accuracy: 0.001)
        for place in Radar.places {
            for t in stride(from: 0, to: 30, by: 0.37) { XCTAssertTrue((0..<Radar.turn).contains(wait(place.angle, t)), "\(place) \(t)") }
        }
    }

    /// Five devices and this one: no circle lies over another, and all of them are on the radar with their names.
    func testEveryDeviceHasItsPlace() {
        for k in [0.8, 1, 1.2] {
            let field = CGRect(x: 0, y: 0, width: Radar.field.width * k, height: Radar.field.height * k)
            let middle = CGPoint(x: field.midX, y: field.midY)
            let all = (0..<Radar.most).map { Radar.point($0, middle, k) }
            for (i, a) in all.enumerated() {
                XCTAssertTrue(field.insetBy(dx: 32, dy: 32).contains(a), "\(i) at \(k)")
                XCTAssertGreaterThan(hypot(a.x - middle.x, a.y - middle.y), 32 + 38, "\(i) at \(k)")
                XCTAssertLessThan(a.y + 32 + 34, field.maxY + 1, "the name of \(i) at \(k)")
                for b in all[(i + 1)...] { XCTAssertGreaterThan(hypot(a.x - b.x, a.y - b.y), 66, "\(i) at \(k)") }
            }
        }
    }
}
