import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

/// What keeps the phone cool: nothing is drawn or counted more often than it can be seen.
@MainActor
final class CalmTests: XCTestCase {
    private func activity(_ done: UInt64, _ total: UInt64?, _ count: UInt32 = 2, speed: UInt64 = 0) -> Activity {
        var a = Activity.none
        (a.downloading, a.done, a.total, a.speed) = (count, done, total, speed)
        return a
    }

    func testTheMarkMovesByWholePercents() {
        let one = PrismStore.Glance(activity(10_100, 1_000_000))
        XCTAssertEqual(one.percent, 1)
        XCTAssertEqual(one, PrismStore.Glance(activity(19_900, 1_000_000, speed: 5_000_000)), "less than a percent and the pace change nothing")
        XCTAssertNotEqual(one, PrismStore.Glance(activity(20_000, 1_000_000)))
        XCTAssertNotEqual(one, PrismStore.Glance(activity(10_100, 1_000_000, 3)))
        XCTAssertNil(PrismStore.Glance(activity(5, nil)).percent)
        XCTAssertNil(PrismStore.Glance(activity(0, 0)).percent)
        XCTAssertEqual(PrismStore.Glance(activity(7, 5)).percent, 100, "a server may say less than it sends")
    }

    func testTheBeamMovesByWhatCanBeSeen() {
        XCTAssertEqual(HeroBeam.seen(0.5001), HeroBeam.seen(0.5))
        XCTAssertNotEqual(HeroBeam.seen(0.504), HeroBeam.seen(0.5))
        XCTAssertEqual(HeroBeam.seen(1.0), 1)
        XCTAssertLessThan(HeroBeam.seen(0.9999) ?? 1, 1, "it is not whole before it is")
        XCTAssertNil(HeroBeam.seen(Double?.none))
        XCTAssertEqual(HeroBeam.seen(UInt64(0)), 0)
        XCTAssertGreaterThan(HeroBeam.seen(UInt64(900)), 0, "slow is not still")
        XCTAssertEqual(HeroBeam.seen(UInt64(3 << 20) + 7), 3 << 20)
    }

    func testAWarmPhoneIsSpared() {
        XCTAssertFalse(SavingPower.needed(lowPower: false, heat: .nominal))
        XCTAssertFalse(SavingPower.needed(lowPower: false, heat: .fair))
        XCTAssertTrue(SavingPower.needed(lowPower: false, heat: .serious))
        XCTAssertTrue(SavingPower.needed(lowPower: false, heat: .critical))
        XCTAssertTrue(SavingPower.needed(lowPower: true, heat: .nominal))
    }

    /// Two want the screen lit; the end of one doesn't let it go dark under the other.
    func testTheScreenStaysLitForEither() {
        defer { (ScreenLight.downloads, ScreenLight.sending) = (false, false) }
        ScreenLight.downloads = true
        ScreenLight.sending = true
        ScreenLight.downloads = false
        XCTAssertTrue(ScreenLight.stays)
        ScreenLight.sending = false
        XCTAssertFalse(ScreenLight.stays)
    }

    /// Numbers wait for their turn and only the newest come; anything else doesn't wait for them.
    func testNumbersComeAtTheirPace() async throws {
        let pipe = EventPipe()
        var steps: [Activity] = []
        pipe.connect { events, _ in for case .activity(let a) in events { steps.append(a) } }
        pipe.onEvent(event: .activity(activity: activity(0, 1000)))
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(steps.count, 1, "the first comes at once")
        for i in 1 ... 20 {
            pipe.onEvent(event: .activity(activity: activity(UInt64(i), 1000, speed: UInt64(i))))
            try await Task.sleep(for: .milliseconds(20))
        }
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertLessThanOrEqual(steps.count, 4)
        XCTAssertEqual(steps.last?.speed, 20)
        let before = steps.count
        pipe.onEvent(event: .activity(activity: activity(21, 1000, 1, speed: 21)))
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(steps.count, before + 1, "one is finished: that doesn't wait")
    }

    /// Asked once without an answer it isn't "finding out" any more: it tries again.
    func testATryAgainIsSaidSo() {
        var item = Sample.item("a", "a.zip", status: .connecting)
        (item.size, item.downloaded) = (nil, 0)
        XCTAssertNotNil(item.asked(nil))
        item.status = .retrying
        XCTAssertNil(item.asked(nil))
    }

    /// Tiles of one row are about as many as those of the next, and names have room.
    func testTilesFillTheirRows() {
        XCTAssertEqual(KindTiles.columns(6, 390), 2)
        XCTAssertEqual(KindTiles.columns(6, 820), 3)
        XCTAssertEqual(KindTiles.columns(5, 1180), 5)
        for width in [320, 390, 700, 820, 1180, 1366] as [CGFloat] {
            for n in 1 ... 9 {
                let c = KindTiles.columns(n, width)
                XCTAssertTrue((1 ... n).contains(c))
                XCTAssertGreaterThanOrEqual((width - 90) / CGFloat(c), n == 1 ? 0 : 115)
            }
        }
    }
}
