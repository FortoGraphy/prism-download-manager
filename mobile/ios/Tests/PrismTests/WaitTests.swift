import AVFoundation
import Foundation
@testable import Prism
import PrismCore
import PrismShared
import SwiftUI
import XCTest

/// What Prism waits for, and what it does when that doesn't come.
@MainActor
final class WaitTests: XCTestCase {
    /// The core doesn't stop when a task is cancelled. A limit that waits for it anyway is none.
    func testALimitIsOne() async throws {
        let start = ContinuousClock.now
        do {
            _ = try await Limit.seconds(0.2) { () -> Int in
                await withCheckedContinuation { c in DispatchQueue.global().asyncAfter(deadline: .now() + 2) { c.resume(returning: 1) } }
            }
            XCTFail("it took two seconds")
        } catch {
            XCTAssertEqual(Problem(error)?.fix, .retry)
        }
        XCTAssertLessThan(ContinuousClock.now - start, .seconds(1))
    }

    func testWhatComesInTime() async throws {
        let one = try await Limit.seconds(5) { 1 }
        XCTAssertEqual(one, 1)
        do {
            _ = try await Limit.seconds(5) { () -> Int in throw Problem("no") }
            XCTFail("an error is an answer too")
        } catch { XCTAssertEqual(Problem(error)?.text.key, "no") }
    }

    /// Leaving the screen doesn't wait for the time either.
    func testLeavingEndsTheWait() async throws {
        let start = ContinuousClock.now
        let task = Task { try await Limit.seconds(5) { () -> Int in try await Task.sleep(for: .seconds(4)); return 1 } }
        try? await Task.sleep(for: .milliseconds(50))
        task.cancel()
        _ = await task.result
        XCTAssertLessThan(ContinuousClock.now - start, .seconds(1))
    }

    /// The system answers a cancelled download only when it could really cancel it.
    func testAnAnswerThatNeverComes() async throws {
        let none = await Once.answer(within: 0.1, or: "late") { _ in }
        XCTAssertEqual(none, "late")
        let twice = await Once.answer(within: 1, or: "late") { answer in
            answer("first")
            answer("second")
        }
        XCTAssertEqual(twice, "first")
    }

    /// The names of screens stop growing where those in the system's bars do.
    func testTheLargestLetters() {
        XCTAssertEqual(TextStyle.title.points(letters: .large, most: 44), 30, accuracy: 0.5)
        for letters in DynamicTypeSize.allCases {
            XCTAssertLessThanOrEqual(TextStyle.title.points(scale: 1.5, letters: letters, most: 44), 44)
        }
        XCTAssertNil(TextStyle.body.most, "what is read grows as far as the user wants")
    }

    /// The longest word beside the prism fits its place at every size of letters.
    func testTheHeroFits() {
        let style = TextStyle.title
        XCTAssertEqual(style.points(for: "Připraveno", within: 190, letters: .large), style.points(letters: .large, most: 44), accuracy: 0.01)
        for letters in DynamicTypeSize.allCases {
            let size = style.points(for: "Připraveno", within: 190, scale: 1.3, letters: letters)
            let font = style.uiFont(most: 44).withSize(size)
            XCTAssertLessThanOrEqual(("Připraveno" as NSString).size(withAttributes: [.font: font]).width, 190)
        }
    }

    /// A name the system's bar would cut stands on the page itself.
    func testANameTooLongForTheBar() {
        XCTAssertTrue(LookModifier.fitsBar("Obecné", width: 320))
        XCTAssertTrue(LookModifier.fitsBar("Oznámení a zvuky", width: 390))
        XCTAssertFalse(LookModifier.fitsBar("Prism Tube a přehrávač", width: 320))
        XCTAssertFalse(LookModifier.fitsBar("Prism Tube a přehrávač a ještě něco", width: 402))
    }

    /// "Not found" is only said when the core has really looked.
    func testToolsThatArentKnownYet() {
        XCTAssertEqual(ToolText.of(nil, known: false), t("Finding out…"))
        XCTAssertEqual(ToolText.of(nil, known: true), t("Not found"))
        XCTAssertEqual(ToolText.of("2026.12.01", known: false), "2026.12.01")
    }

    /// After a crash of the system's media service the old player is dead.
    func testTheMediaServiceStartsAgain() {
        let player = Player()
        player.open([PlayerMedia(path: "/nothing/here.mp4")])
        let old = player.av
        XCTAssertTrue(player.wanted)
        NotificationCenter.default.post(name: AVAudioSession.mediaServicesWereResetNotification, object: nil)
        XCTAssertFalse(player.av === old, "a new one")
        XCTAssertTrue(player.surface.pictures.player === player.av)
        XCTAssertFalse(player.wanted, "it waits for the user")
        player.close()
    }
}
