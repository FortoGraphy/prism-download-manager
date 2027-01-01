import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

/// A phone played second by second: what `Stay` decides is done as `Background` does it, and written
/// down with its time.
private struct Phone {
    var stay = Stay()
    var work = Work()
    var at: TimeInterval = 1000
    var may = true
    /// How many of the running ones the system can take.
    var plain = 0
    /// How long the system waits before it gives a task; nil: never.
    var gives: TimeInterval? = 0
    /// Bytes come in every second while something runs and isn't joined.
    var flows = true
    var log: [String] = []
    /// Seconds with a task.
    var awake = 0
    /// "Keep going with the screen off", and whether the system lets it play.
    var keeps = false
    var sounds = true
    /// Seconds behind other apps in which it played.
    var played = 0
    private var asked: TimeInterval?
    private let begun: TimeInterval = 1000

    init(busy: Int = 1, plain: Int = 0) {
        work.busy = busy
        self.plain = plain
        stay.came(at: at)
    }

    var names: [String] { log.map { String($0.split(separator: " ")[1]) } }
    var told: [String] { names.filter { $0.hasPrefix("tell") } }

    private mutating func note(_ text: String) { log.append("\(Int(at - begun)) \(text)") }

    mutating func act(_ acts: [Stay.Act]) {
        for a in acts {
            switch a {
            case .ask:
                note("ask")
                asked = at
            case .withdraw:
                note("withdraw")
                asked = nil
            case .handOver:
                note("handOver")
                // The system has them now, also those that waited.
                let run = min(plain, work.busy), wait = min(plain - run, work.offline)
                (work.busy, work.offline, work.system, plain) = (work.busy - run, work.offline - wait, work.system + run + wait, 0)
            case .tell(let why): note("tell.\(why.rawValue)")
            case .finish(let why): note("finish.\(why.rawValue)")
            }
            // What keeps Prism awake is given back at the very end, or the rest of it would never be done.
            if case .finish = a { XCTAssertEqual(a, acts.last) }
        }
        if let since = asked, let gives, at - since >= gives { give() }
    }

    mutating func give() {
        asked = nil
        note("given")
        act(stay.given(work, at: at))
    }

    mutating func run(_ seconds: Int) {
        for _ in 0..<seconds {
            at += 1
            if work.busy > 0, flows {
                work.bytes += 1_000_000
                work.came += 1
            }
            if stay.given { awake += 1 }
            if stay.plays, stay.away { played += 1 }
            play()
            act(stay.look(work, at: at, may: may && !stay.away))
        }
    }

    /// As `Background.play` does it, before each look.
    private mutating func play() {
        guard stay.wantsSound(work, at: at) else { return }
        if sounds {
            stay.played(at: at)
            note("plays")
        } else {
            stay.silenced(at: at)
            note("mute")
        }
    }

    mutating func leave(soon: Bool = false) {
        stay.leaves(work, at: at, sound: keeps)
        play()
        act(stay.leaving(work, plain: plain, offers: plain > 0 && !stay.plays, soon: soon, at: at, may: may))
        stay.left(at: at)
    }

    /// A call, an alarm.
    mutating func call() {
        sounds = false
        stay.silenced(at: at)
        note("silenced")
    }

    mutating func callOver() {
        sounds = true
        stay.quietAgain(at: at)
        run(1)
    }

    /// What Prism does when the system starts it for a short while and then ends that.
    mutating func wake() {
        guard stay.wakes(onScreen: !stay.away) else { return note("sent back") }
        stay.left(at: at)
        run(25)
        act(stay.wakeOver(cut: work.any))
    }

    /// Without a task, second by second: whether Prism still has something to stay for. Returns how long it did.
    mutating func short(_ seconds: Int = 25) -> Int {
        for s in 0..<seconds {
            guard stay.worth(work, at: at), !stay.given else { return s }
            run(1)
        }
        timeOver()
        return seconds
    }

    mutating func offline(_ on: Bool) {
        if on { (work.offline, work.busy) = (work.busy, 0) } else { (work.busy, work.offline) = (work.offline, 0) }
    }

    /// Without a task: the half a minute is over.
    mutating func timeOver() { act(stay.timeOver(work, at: at)) }
}

final class BackgroundTests: XCTestCase {
    // ----- an outage

    func testAShortOutageChangesNothing() {
        for seconds in [5, 60, 240] {
            var p = Phone()
            p.run(10)
            p.leave()
            p.run(30)
            p.offline(true)
            p.run(seconds)
            p.offline(false)
            p.run(120)
            XCTAssertEqual(p.names, ["ask", "given"], "\(seconds) s without a connection")
            XCTAssertTrue(p.stay.given)
        }
    }

    func testALongOutageGivesTheTaskBackAndSaysSo() {
        var p = Phone(busy: 2, plain: 1)
        p.run(10)
        p.leave()
        p.offline(true)
        p.run(600)
        XCTAssertEqual(p.names, ["ask", "given", "handOver", "tell.offline", "finish.offline"])
        XCTAssertEqual(p.log.last, "310 finish.offline")
        // Not the ten minutes, and nothing more after that.
        XCTAssertLessThanOrEqual(p.awake, 311)
        XCTAssertFalse(p.stay.given)
    }

    func testAConnectionThatOnlyFlickersDoesNotKeepThePhoneAwake() {
        var p = Phone()
        p.run(10)
        p.leave()
        for _ in 0..<60 {
            p.offline(true)
            p.run(55)
            p.offline(false)
            p.run(5)
        }
        XCTAssertEqual(p.names.last, "finish.offline")
        XCTAssertLessThan(p.awake, 420)
        // Half of the time something comes: that is worth it.
        p = Phone()
        p.run(10)
        p.leave()
        for _ in 0..<60 {
            p.offline(true)
            p.run(30)
            p.offline(false)
            p.run(30)
        }
        XCTAssertTrue(p.stay.given)
    }

    func testOnMobileDataItWaitsForWiFiOnlyForAWhile() {
        var p = Phone()
        p.run(10)
        p.leave()
        p.offline(true)
        p.run(5)
        (p.work.offline, p.work.wifi) = (0, 1)
        p.run(300)
        XCTAssertEqual(p.names, ["ask", "given", "handOver", "tell.wifi", "finish.wifi"])
        XCTAssertLessThan(p.awake, 140)
    }

    func testABatteryToBeSavedEndsItSoon() {
        var p = Phone()
        p.run(10)
        p.leave()
        (p.work.busy, p.work.power) = (0, 1)
        p.run(60)
        XCTAssertEqual(p.names.suffix(2), ["tell.power", "finish.power"])
        XCTAssertLessThan(p.awake, 30)
    }

    /// The system calls it online and nothing comes: a lift, a dead server, a torrent without peers.
    func testADownloadWithoutBytesIsNotWaitedForForEver() {
        var p = Phone()
        p.run(10)
        p.leave()
        p.flows = false
        p.run(3600)
        XCTAssertEqual(p.names, ["ask", "given", "handOver", "tell.still", "finish.still"])
        XCTAssertLessThan(p.awake, 340)
    }

    // ----- one after another

    func testOneEndsAndTheNextBegins() {
        var p = Phone()
        p.run(20)
        p.leave()
        p.work.busy = 0
        p.run(4)
        p.work.busy = 1
        p.run(60)
        XCTAssertEqual(p.names, ["ask", "given"])
        p.work.busy = 0
        p.run(60)
        XCTAssertEqual(p.names, ["ask", "given", "finish.done"], "over is over, and nobody has to be told")
    }

    func testJoiningForThreeMinutesIsWork() {
        var p = Phone()
        p.run(20)
        p.leave()
        p.flows = false
        p.work.works = true
        p.run(180)
        XCTAssertTrue(p.stay.given)
        (p.work.busy, p.work.works) = (0, false)
        p.run(10)
        XCTAssertEqual(p.names, ["ask", "given", "finish.done"])
    }

    /// A torrent that is here and only seeds isn't work (`Work` doesn't count it).
    func testADoneTorrentGivesTheTaskBack() {
        var p = Phone()
        p.run(20)
        p.leave()
        p.run(100)
        p.work = Work()
        p.run(7 * 3600)
        XCTAssertEqual(p.names, ["ask", "given", "finish.done"])
        XCTAssertLessThan(p.awake, 130)
    }

    // ----- the system says no, or ends it

    func testTheSystemEndsItAndOneNotificationIsEnough() {
        var p = Phone(busy: 3, plain: 1)
        p.run(20)
        p.leave()
        p.run(300)
        p.act(p.stay.ended(at: p.at))
        p.run(20)
        p.timeOver()
        p.timeOver()
        XCTAssertEqual(p.names, ["ask", "given", "handOver", "handOver", "tell.system", "handOver"])
        XCTAssertEqual(p.work.busy, 2, "the plain one is the system's now")
        // The next leaving is another one.
        p.stay.came(at: p.at)
        p.run(5)
        XCTAssertTrue(p.stay.given, "asked again as soon as Prism is back")
        p.leave()
        p.act(p.stay.ended(at: p.at))
        p.timeOver()
        XCTAssertEqual(p.told.count, 2)
    }

    func testWhatIsDoneInTheShortTimeIsNotReported() {
        var p = Phone()
        p.run(20)
        p.leave()
        p.act(p.stay.ended(at: p.at))
        p.work.busy = 0
        p.run(10)
        XCTAssertEqual(p.told, [])
    }

    func testRefusedAtFirstAndGivenLater() {
        var p = Phone()
        p.gives = nil
        p.run(1)
        var tries: [Int] = []
        for _ in 0..<200 {
            if p.stay.asked {
                tries.append(Int(p.at - 1000))
                p.stay.refused(never: false, at: p.at)
            }
            p.run(1)
        }
        XCTAssertEqual(tries, [1, 6, 21, 51, 111, 171])
        p.gives = 0
        p.run(60)
        XCTAssertTrue(p.stay.given)
        p.leave()
        p.run(600)
        XCTAssertTrue(p.stay.given)
        XCTAssertEqual(p.told, [])
    }

    func testARefusalForGoodIsAskedAgainOnlyAfterTheNextOpening() {
        var p = Phone()
        p.gives = nil
        p.run(1)
        p.stay.refused(never: true, at: p.at)
        p.run(600)
        XCTAssertEqual(p.names, ["ask"])
        p.leave()
        XCTAssertEqual(p.names, ["ask"])
        p.stay.came(at: p.at)
        p.run(1)
        XCTAssertEqual(p.names, ["ask", "ask"])
    }

    func testANewDownloadIsWorthAnotherTry() {
        var p = Phone()
        p.gives = nil
        p.run(1)
        for _ in 0..<4 { p.stay.refused(never: false, at: p.at) }
        p.run(20)
        XCTAssertEqual(p.names, ["ask"])
        p.gives = 0
        p.work.busy = 2
        p.run(3)
        XCTAssertTrue(p.stay.given)
    }

    func testARefusedOneIsAskedOnceMoreInTheMomentOfLeaving() {
        var p = Phone()
        p.gives = nil
        p.run(1)
        p.stay.refused(never: false, at: p.at)
        p.gives = 0
        p.leave()
        XCTAssertEqual(p.names, ["ask", "ask", "given"])
        p.run(100)
        XCTAssertTrue(p.stay.given)
    }

    func testAnOldRequestIsMadeAnew() {
        var p = Phone()
        p.gives = nil
        p.run(65)
        XCTAssertEqual(p.names, ["ask", "withdraw", "ask"])
        // Left meanwhile: only the one in the queue is left, nobody can ask for another.
        p.leave()
        p.run(200)
        XCTAssertEqual(p.names, ["ask", "withdraw", "ask"])
        p.give()
        p.run(100)
        XCTAssertTrue(p.stay.given)
    }

    // ----- shared from another app and left at once

    func testSharedAndLeftAtOnce() {
        var p = Phone(busy: 0)
        p.stay.expect(at: p.at)
        p.run(1)
        XCTAssertEqual(p.names, ["ask", "given"], "asked before there is anything in the list")
        p.leave()
        // The page is read, then the download runs.
        p.run(3)
        p.work.works = true
        p.run(12)
        (p.work.works, p.work.busy) = (false, 1)
        p.run(300)
        XCTAssertTrue(p.stay.given)
        p.work.busy = 0
        p.run(10)
        XCTAssertEqual(p.names.last, "finish.done")
    }

    /// Tapped in the browser, and Prism left while the server or the page is still being asked: the
    /// download stood still until the next opening.
    func testTappedAndLeftBeforeItIsInTheList() {
        for left in [0, 1] {
            var p = Phone(busy: 0)
            p.work.works = true
            // On the screen, or only in the moment of leaving.
            p.run(left)
            p.leave()
            XCTAssertEqual(p.names.first, "ask")
            p.run(12)
            (p.work.works, p.work.busy) = (false, 1)
            p.run(300)
            XCTAssertTrue(p.stay.given)
            XCTAssertEqual(p.told, [])
            p.work.busy = 0
            p.run(10)
            XCTAssertEqual(p.names.last, "finish.done")
        }
    }

    /// What the button asks about is known to those who decide about the background, from the tap on.
    func testATapIsWorkUntilItIsAnswered() {
        let slip = Slip()
        var seen: [Int] = []
        slip.begins = { seen.append(slip.asking.count) }
        let id = slip.look("a.zip", url: "https://a.test/a.zip")
        XCTAssertEqual(seen, [1])
        slip.over(id, url: "https://a.test/a.zip")
        XCTAssertTrue(slip.asking.isEmpty)
    }

    func testNothingCameOfWhatWasShared() {
        var p = Phone(busy: 0)
        p.stay.expect(at: p.at)
        p.run(60)
        XCTAssertEqual(p.names, ["ask", "given", "finish.done"])
        XCTAssertLessThan(p.awake, 30)
    }

    // ----- leaving

    func testLeavingWithPlainFilesAndNoTask() {
        var p = Phone(busy: 2, plain: 2)
        p.may = false
        p.run(5)
        p.leave()
        XCTAssertEqual(p.names, ["handOver"])
        p.run(30)
        XCTAssertEqual(p.names, ["handOver"], "the system has all of it, nobody waits")
    }

    func testWhatIsDoneInAMomentStaysWithPrism() {
        var p = Phone(busy: 1, plain: 1)
        p.may = false
        p.run(5)
        p.leave(soon: true)
        XCTAssertEqual(p.names, [])
        p.run(20)
        p.timeOver()
        XCTAssertEqual(p.names, ["handOver", "tell.system"])
    }

    /// A video added without a connection: nothing has run yet, and the user expects it all the same.
    func testWhatWaitsForAConnectionAtLeavingHasItsTime() {
        var p = Phone(busy: 0)
        p.work.offline = 1
        p.run(5)
        XCTAssertEqual(p.names, [], "on the screen it needs nothing")
        p.leave()
        XCTAssertEqual(p.names, ["ask", "given"], "asked in the last moment anybody can")
        p.run(120)
        p.offline(false)
        p.run(60)
        p.work.busy = 0
        p.run(10)
        XCTAssertEqual(p.names, ["ask", "given", "finish.done"])
    }

    func testAnOutageIsToldAboutOnce() {
        var p = Phone(busy: 0)
        p.may = false
        p.work.offline = 1
        p.leave()
        XCTAssertEqual(p.short(), 25)
        XCTAssertEqual(p.told, ["tell.offline"])
        for _ in 0..<3 {
            p.stay.came(at: p.at)
            p.run(30)
            p.leave()
            XCTAssertEqual(p.short(), 25, "the connection may come back now")
        }
        XCTAssertEqual(p.told, ["tell.offline"], "still the same outage")
        // It went on, and the next outage is news.
        p.stay.came(at: p.at)
        p.offline(false)
        p.run(30)
        p.offline(true)
        p.leave()
        _ = p.short()
        XCTAssertEqual(p.told, ["tell.offline", "tell.offline"])
    }

    /// What waits for Wi-Fi or a charger for long is no news, and Prism needn't stay awake for it.
    func testWhatTheUserLetWaitIsNotReported() {
        var p = Phone(busy: 0)
        (p.work.wifi, p.work.power) = (1, 1)
        p.run(5)
        p.leave()
        XCTAssertEqual(p.names, [])
        XCTAssertEqual(p.short(), 0)
        p.timeOver()
        XCTAssertEqual(p.told, [])
    }

    /// From Wi-Fi to mobile data, and home in those few seconds: without a task it still has its half a minute.
    func testLeavingInTheMiddleOfAChangeOfNetwork() {
        for back in [3, 100] {
            var p = Phone()
            p.may = false
            p.run(30)
            p.offline(true)
            p.run(3)
            p.leave()
            p.run(back)
            if back == 3 {
                XCTAssertTrue(p.stay.worth(p.work, at: p.at))
                p.offline(false)
                p.run(5)
                p.work.busy = 0
                _ = p.short()
                XCTAssertEqual(p.told, [], "it was back in time")
            } else {
                p.timeOver()
                XCTAssertEqual(p.told, ["tell.offline"])
            }
        }
    }

    /// Waiting on the screen costs nothing and takes nothing from the time after leaving.
    func testAnOutageOnTheScreenDoesNotUseUpThePatience() {
        for seconds in [290, 1200] {
            var p = Phone()
            p.run(10)
            p.offline(true)
            p.run(seconds)
            XCTAssertTrue(p.stay.given)
            p.leave()
            p.run(290)
            XCTAssertEqual(p.names, ["ask", "given"], "left after \(seconds) s without a connection")
            p.run(20)
            XCTAssertEqual(p.names, ["ask", "given", "handOver", "tell.offline", "finish.offline"])
        }
        // The same with a server that has stopped sending.
        var p = Phone()
        p.run(10)
        p.flows = false
        p.run(400)
        p.leave()
        p.run(290)
        XCTAssertTrue(p.stay.given)
    }

    /// The file is here in seconds, and the video beside it isn't: it has to be asked for all the same.
    func testAFileThatIsNearlyHereDoesNotHideAVideo() {
        for soon in [false, true] {
            var p = Phone(busy: 2, plain: 1)
            p.gives = nil
            p.run(1)
            p.stay.refused(never: false, at: p.at)
            p.leave(soon: soon)
            XCTAssertEqual(p.names.filter { $0 == "ask" }.count, 2, "soon: \(soon)")
            XCTAssertEqual(p.names.contains("handOver"), !soon)
        }
    }

    // ----- silence

    func testSilenceGoesOnWhenTheSystemEndsTheTask() {
        var p = Phone(busy: 2, plain: 1)
        p.keeps = true
        p.run(20)
        p.leave()
        p.run(100)
        p.act(p.stay.ended(at: p.at))
        p.run(1800)
        p.timeOver()
        XCTAssertTrue(p.stay.plays)
        XCTAssertEqual(p.work.busy, 2, "nothing was given to the system")
        p.work.busy = 0
        p.run(60)
        XCTAssertEqual(p.names, ["ask", "given", "plays", "finish.done"], "nobody is told that it stopped")
        XCTAssertEqual(p.stay.sound, .none)
        XCTAssertFalse(p.stay.awake)
        XCTAssertLessThan(p.played, 1910)
    }

    /// An older system, or a signature without the names of the tasks.
    func testSilenceAloneIsEnough() {
        var p = Phone(busy: 2, plain: 2)
        (p.keeps, p.may) = (true, false)
        p.run(20)
        p.leave()
        p.run(3600)
        XCTAssertEqual(p.names, ["plays"])
        XCTAssertEqual(p.short(), 0 + 25, "worth something, and the short time ends nothing")
        XCTAssertEqual(p.names, ["plays"])
        p.work = Work()
        p.run(10)
        XCTAssertEqual(p.names, ["plays", "finish.done"])
    }

    func testSilenceOnlyWithSomethingToDo() {
        // Nothing runs.
        var p = Phone(busy: 0)
        p.keeps = true
        p.run(100)
        p.leave()
        p.run(100)
        XCTAssertEqual(p.names, [])
        // Only something the user let wait.
        p = Phone(busy: 0)
        p.keeps = true
        p.work.wifi = 1
        p.run(100)
        p.leave()
        p.run(100)
        XCTAssertEqual(p.names, [])
        // On the screen never, and without the setting never.
        p = Phone()
        p.keeps = true
        p.run(100)
        XCTAssertEqual(p.names, ["ask", "given"])
        p.keeps = false
        p.leave()
        p.run(100)
        XCTAssertEqual(p.names, ["ask", "given"])
        XCTAssertEqual(p.played, 0)
        // Only the system's own files are left.
        p = Phone(busy: 0)
        p.keeps = true
        p.work.system = 3
        p.run(100)
        p.leave()
        p.run(100)
        XCTAssertEqual(p.played, 0)
    }

    /// The phone isn't kept awake for a connection that doesn't come back.
    func testThePatienceEndsTheSilenceToo() {
        for (wait, seconds) in [("offline", 300), ("wifi", 120), ("still", 315)] {
            var p = Phone()
            (p.keeps, p.may) = (true, false)
            p.run(20)
            p.leave()
            p.run(5)
            switch wait {
            case "offline": p.offline(true)
            case "wifi": (p.work.busy, p.work.wifi) = (0, 1)
            default: p.flows = false
            }
            p.run(3600)
            XCTAssertEqual(p.names, ["plays", "handOver", "tell.\(wait)", "finish.\(wait)"])
            XCTAssertLessThanOrEqual(p.played, seconds + 10, wait)
            XCTAssertGreaterThan(p.played, seconds - 10, wait)
            XCTAssertEqual(p.stay.sound, .none)
        }
        // A tunnel is not the end.
        var p = Phone()
        (p.keeps, p.may) = (true, false)
        p.run(20)
        p.leave()
        p.offline(true)
        p.run(200)
        p.offline(false)
        p.run(600)
        XCTAssertEqual(p.names, ["plays"])
    }

    /// More than twenty servers that say nothing, each with a part of a file here: one after another is asked again,
    /// and every question looks as if something new had begun.
    func testQuestionsToSilentServersEndTheSilence() {
        for task in [false, true] {
            var p = Phone()
            (p.keeps, p.may) = (true, task)
            p.run(20)
            p.leave()
            p.run(600)
            p.flows = false
            func ask(_ hours: Int) {
                for _ in 0..<(hours * 360) {
                    p.work.bytes += 5_000_000
                    p.run(10)
                }
            }
            let first = task ? ["ask", "given", "plays"] : ["plays"], over = ["handOver", "tell.still", "finish.still"]
            ask(4)
            XCTAssertEqual(p.names, first + over)
            XCTAssertLessThan(p.played, 600 + 1215)
            XCTAssertGreaterThan(p.played, 600 + 1185, "a server may take its time")
            // One of them has answered, and Prism is still awake: with a look every few seconds it hears of it.
            p.flows = true
            p.run(3)
            XCTAssertTrue(p.stay.plays)
            p.flows = false
            ask(4)
            XCTAssertEqual(p.names, first + over + ["plays"] + over)
            // And whoever opens Prism and leaves it again begins anew.
            p.stay.came(at: p.at)
            p.leave()
            XCTAssertTrue(p.stay.plays)
        }
    }

    /// Alarms that take the silence and give it back don't make the wait longer.
    func testAnAlarmDoesNotMoveTheCeiling() {
        var p = Phone()
        (p.keeps, p.may) = (true, false)
        p.run(20)
        p.leave()
        p.flows = false
        for _ in 0..<200 {
            for _ in 0..<30 {
                p.work.bytes += 5_000_000
                p.run(10)
            }
            p.call()
            p.run(5)
            p.callOver()
        }
        XCTAssertEqual(p.names.last { $0 != "silenced" }, "finish.still")
        XCTAssertEqual(p.names.count { $0 == "finish.still" }, 1)
        XCTAssertLessThan(p.played, 1215)
        XCTAssertFalse(p.stay.plays)
    }

    /// A long film is made smaller: no server is asked, and it is as good as bytes.
    func testAConversionOfTwoHoursIsWork() {
        var p = Phone(busy: 0)
        (p.keeps, p.may, p.work.works) = (true, false, true)
        p.run(20)
        p.leave()
        for _ in 0..<120 {
            p.work.came += 1
            p.run(60)
        }
        XCTAssertEqual(p.names, ["plays"])
        // It hangs.
        p.run(7200)
        XCTAssertEqual(p.names, ["plays", "handOver", "tell.still", "finish.still"])
    }

    func testWhatReallyCame() {
        var arrivals = Arrivals()
        var done: Set<String> = []
        func look(_ items: [Item], _ progress: [String: (Status, UInt64)] = [:], jobs: [MediaJob] = [], sent: [Transfer] = []) -> Bool {
            let before = arrivals.count
            let parts = Arrivals.parts(items, { id in
                progress[id].map { Progress(id: id, status: $0.0, downloaded: $0.1, size: 1000, speed: 0, etaSecs: nil, connections: 0, detail: nil, fraction: nil) }
            }, jobs: jobs, sent: sent)
            arrivals.look(parts) { done.contains($0) }
            return arrivals.count != before
        }
        func item(_ id: String, _ status: Status, _ n: UInt64) -> Item { Sample.item(id, id, status: status, done: n) }
        let waits = item("a", .queued, 0), other = item("b", .queued, 400)
        XCTAssertFalse(look([waits, other]))
        // Asked again: what it had before isn't news, neither at once nor when it is counted a moment later.
        XCTAssertFalse(look([item("a", .connecting, 0), item("b", .connecting, 400)], ["a": (.connecting, 0), "b": (.connecting, 400)]))
        XCTAssertFalse(look([waits, item("b", .retrying, 400)], ["b": (.retrying, 400)]))
        XCTAssertFalse(look([waits, item("b", .connecting, 0)], ["b": (.connecting, 0)]))
        XCTAssertFalse(look([waits, item("b", .downloading, 400)], ["b": (.downloading, 400)]))
        XCTAssertFalse(look([waits, item("c", .downloading, 700)], ["c": (.downloading, 700)]), "one more in the list")
        // Bytes, also after a server that has to begin again.
        XCTAssertTrue(look([waits, item("c", .downloading, 700)], ["c": (.downloading, 701)]))
        XCTAssertFalse(look([waits, item("c", .downloading, 700)], ["c": (.downloading, 0)]))
        XCTAssertTrue(look([waits, item("c", .downloading, 700)], ["c": (.downloading, 5)]))
        // Small files that are here between two looks.
        done = ["a"]
        XCTAssertTrue(look([item("c", .downloading, 5)], ["c": (.downloading, 5)]))
        XCTAssertFalse(look([]), "deleted, or the system has it")
        func job(_ attempt: UInt32, _ progress: Double?) -> MediaJob {
            MediaJob(id: "j", op: "shrink", name: "a", inputs: [], output: nil, state: .running, progress: progress, problem: nil, before: 0, after: nil, createdAt: 0, attempt: attempt)
        }
        XCTAssertFalse(look([], jobs: [job(1, 0.5)]))
        XCTAssertTrue(look([], jobs: [job(1, 0.6)]))
        XCTAssertTrue(look([], jobs: [job(2, 0)]))
        XCTAssertFalse(look([], jobs: [job(2, 0)]))
        // Joined: the bytes are all here, and how far it is moves.
        func joined(_ f: Double) -> [Arrivals.Part] { Arrivals.parts([item("v", .processing, 9)], { _ in Sample.progress(item("v", .processing, 9), f, speed: 0) }) }
        XCTAssertEqual(joined(0.25).map(\.id), ["v", "v part"])
        let n = arrivals.count
        arrivals.look(joined(0.25)) { _ in false }
        XCTAssertEqual(arrivals.count, n)
        arrivals.look(joined(0.5)) { _ in false }
        XCTAssertEqual(arrivals.count, n + 1)
    }

    /// Everything goes on as without the setting.
    func testSilenceThatCannotBeStarted() {
        var with = Phone(busy: 3, plain: 1), without = with
        (with.keeps, with.sounds) = (true, false)
        func play(_ p: inout Phone) {
            p.run(20)
            p.leave()
            p.run(300)
            p.act(p.stay.ended(at: p.at))
            p.run(20)
            p.timeOver()
        }
        play(&with)
        play(&without)
        XCTAssertEqual(with.names.filter { $0 != "mute" }, without.names)
        XCTAssertEqual(with.told, ["tell.system"])
        // Not tried every second.
        XCTAssertLessThan(with.names.count { $0 == "mute" }, 12)
        // It can later, while Prism still has a task.
        var p = Phone()
        (p.keeps, p.sounds) = (true, false)
        p.run(20)
        p.leave()
        p.run(30)
        p.sounds = true
        p.run(60)
        XCTAssertTrue(p.stay.plays)
    }

    func testACallTakesTheSilenceAndGivesItBack() {
        // With a task nothing stops.
        var p = Phone()
        p.keeps = true
        p.run(20)
        p.leave()
        p.run(60)
        p.call()
        p.run(120)
        p.callOver()
        XCTAssertTrue(p.stay.plays)
        XCTAssertEqual(p.told, [])
        // Without one Prism has its short time, says that it has stopped, and goes on after the call.
        p = Phone()
        (p.keeps, p.may) = (true, false)
        p.run(20)
        p.leave()
        p.run(60)
        p.call()
        XCTAssertFalse(p.stay.awake)
        _ = p.short()
        XCTAssertEqual(p.told, ["tell.system"])
        // Asleep.
        p.at += 600
        p.callOver()
        XCTAssertTrue(p.stay.plays)
        XCTAssertFalse(p.stay.told)
        p.run(600)
        XCTAssertTrue(p.stay.plays)
        p.work.busy = 0
        p.run(10)
        XCTAssertEqual(p.names.last, "finish.done")
        XCTAssertEqual(p.told.count, 1)
    }

    /// Told that all has stopped, the user expects nothing: a sound that begins again only to wait would keep
    /// the phone awake once more.
    func testAfterTheWordNothingPlaysOnlyToWait() {
        var p = Phone()
        (p.keeps, p.sounds, p.may) = (true, false, false)
        p.run(20)
        p.offline(true)
        p.leave()
        p.run(25)
        p.timeOver()
        XCTAssertEqual(p.told, ["tell.offline"])
        p.sounds = true
        p.run(300)
        XCTAssertFalse(p.stay.plays)
        p.offline(false)
        p.run(60)
        XCTAssertTrue(p.stay.plays)
    }

    func testBackOnTheScreenAndWithTheModeOffItIsQuiet() {
        var p = Phone()
        (p.keeps, p.may) = (true, false)
        p.run(20)
        p.leave()
        p.run(20)
        p.stay.came(at: p.at)
        XCTAssertEqual(p.stay.sound, .none)
        p.run(100)
        XCTAssertEqual(p.stay.sound, .none)
        p.leave()
        XCTAssertTrue(p.stay.plays)
        p.stay.off()
        p.run(100)
        XCTAssertFalse(p.stay.plays)
        XCTAssertFalse(p.stay.awake)
    }

    /// Started by the system behind other apps, Prism never begins to play: only a leaving does it.
    func testASystemStartIsQuiet() {
        var p = Phone()
        (p.keeps, p.may) = (true, false)
        p.wake()
        XCTAssertEqual(p.played, 0)
        XCTAssertFalse(p.names.contains("plays"))
        // And while it plays, such a start is sent back.
        p.stay.came(at: p.at)
        p.leave()
        XCTAssertFalse(p.stay.wakes(onScreen: false))
        XCTAssertEqual(p.stay.wakeOver(cut: true), [])
    }

    /// The next one begins in the settling time, as with a task.
    func testSilenceBetweenTwoDownloads() {
        var p = Phone()
        (p.keeps, p.may) = (true, false)
        p.run(20)
        p.leave()
        for _ in 0..<5 {
            p.work.busy = 0
            p.run(4)
            p.work.busy = 1
            p.run(60)
        }
        XCTAssertEqual(p.names, ["plays"])
    }

    // ----- the offer of that setting

    func testItIsOfferedOnceAndOnlyAfterAStop() {
        var s = KeepOffer.State()
        s.back(left: true)
        XCTAssertFalse(s.shows(on: false, mode: .auto), "nothing has stopped")
        s.due = true
        XCTAssertFalse(s.shows(on: false, mode: .auto), "not before Prism is back")
        s.back(left: false)
        XCTAssertFalse(s.shows(on: false, mode: .auto), "the system has finished it meanwhile")
        XCTAssertFalse(s.due)
        s.due = true
        s = KeepOffer.State(s.kept)
        s.back(left: true)
        XCTAssertTrue(s.shows(on: false, mode: .auto), "also when the system ended Prism in between")
        XCTAssertTrue(s.shows(on: false, mode: .system))
        XCTAssertFalse(s.shows(on: true, mode: .auto))
        XCTAssertFalse(s.shows(on: false, mode: .appOnly))
        s = KeepOffer.State(s.kept)
        XCTAssertTrue(s.shows(on: false, mode: .auto), "it stays until it is answered")
        s.close()
        for _ in 0..<3 {
            s = KeepOffer.State(s.kept)
            s.due = true
            s.back(left: true)
            XCTAssertFalse(s.shows(on: false, mode: .auto), "never again")
        }
    }

    // ----- the files are the system's

    /// "Download" and home at once: the file went to the system, and the task comes a moment later.
    func testATaskThatComesAfterTheFilesHaveGone() {
        for late in [0, 2, 40] {
            var p = Phone(busy: 1, plain: 1)
            p.gives = nil
            p.run(1)
            XCTAssertTrue(p.stay.asked)
            p.leave()
            p.run(min(late, 3))
            p.at += TimeInterval(max(0, late - 3))
            p.give()
            XCTAssertEqual(p.names, ["ask", "handOver", "given", "finish.handed"], "\(late) s after leaving")
            p.run(20)
            XCTAssertFalse(p.names.contains("finish.done"), "nothing is finished")
            XCTAssertFalse(p.stay.given)
        }
    }

    /// A video beside it: that one goes on in the task, and at its end the file is still on its way.
    func testTheEndOfATaskIsNotTheEndOfTheSystemsFiles() {
        var p = Phone(busy: 2, plain: 1)
        p.gives = nil
        p.run(1)
        p.leave()
        p.give()
        p.run(100)
        XCTAssertTrue(p.stay.given)
        p.work.busy = 0
        p.run(10)
        XCTAssertEqual(p.names, ["ask", "handOver", "given", "finish.handed"])
        XCTAssertEqual(p.told, [])
    }

    func testARequestNobodyNeedsIsTakenBack() {
        var p = Phone(busy: 1, plain: 1)
        p.gives = nil
        p.run(1)
        p.leave()
        p.act(p.stay.unneeded(p.work, at: p.at))
        XCTAssertEqual(p.names, ["ask", "handOver", "withdraw"])
        // With a video left it stays in the queue.
        p = Phone(busy: 2, plain: 1)
        p.gives = nil
        p.run(1)
        p.leave()
        p.act(p.stay.unneeded(p.work, at: p.at))
        XCTAssertEqual(p.names, ["ask", "handOver"])
    }

    // ----- the system's own wakes

    func testAWakeDuringATaskChangesNothing() {
        var p = Phone(busy: 1, plain: 1)
        p.run(10)
        p.leave()
        p.run(900)
        p.wake()
        p.run(900)
        XCTAssertEqual(p.names, ["ask", "given", "sent"], "the file stays in the task")
        XCTAssertTrue(p.stay.given)
        XCTAssertEqual(p.work.system, 0)
    }

    func testAWakeOnTheScreenChangesNothing() {
        var p = Phone(busy: 1, plain: 1)
        p.may = false
        p.run(10)
        p.wake()
        XCTAssertEqual(p.names, ["sent"])
        XCTAssertFalse(p.stay.away)
    }

    /// Without a task that while is used, and what isn't done goes to the system, unless a task has come.
    func testAWakeWithoutATask() {
        var p = Phone(busy: 1, plain: 1)
        p.may = false
        p.gives = nil
        p.run(10)
        p.stay.left(at: p.at)
        p.wake()
        XCTAssertEqual(p.names, ["handOver"])
        p = Phone(busy: 1, plain: 1)
        p.stay.left(at: p.at)
        XCTAssertTrue(p.stay.wakes(onScreen: false))
        p.run(5)
        p.give()
        XCTAssertEqual(p.stay.wakeOver(cut: true), [])
    }

    // ----- a task from the queue

    /// The short time was over and said so; then the task comes after all, runs, and the system ends it.
    func testATaskAfterTheLastWord() {
        var p = Phone()
        p.gives = nil
        p.run(1)
        p.leave()
        XCTAssertEqual(p.short(), 25)
        XCTAssertEqual(p.told, ["tell.system"])
        // Prism slept for a while.
        p.at += 400
        p.give()
        XCTAssertFalse(p.stay.told)
        p.run(600)
        XCTAssertTrue(p.stay.given, "the sleep wasn't waiting")
        p.act(p.stay.ended(at: p.at))
        p.timeOver()
        XCTAssertEqual(p.told, ["tell.system", "tell.system"], "it stopped again, and the first one was taken away")
    }

    /// One ended, the next one begins in a moment: Prism isn't put to sleep between them.
    func testTheShortTimeLastsOverAGap() {
        var p = Phone()
        p.may = false
        p.run(10)
        p.leave()
        p.run(2)
        p.work.busy = 0
        p.run(3)
        XCTAssertTrue(p.stay.worth(p.work, at: p.at))
        p.run(4)
        XCTAssertFalse(p.stay.worth(p.work, at: p.at))
    }

    // ----- what counts as work

    func testWhatCountsAsWork() {
        func item(_ id: String, _ status: Status, _ hold: Hold? = nil) -> Item {
            var i = Sample.item(id, id, status: status, hold: hold)
            i.trashed = id == "trash"
            return i
        }
        let all = [
            item("run", .downloading), item("next", .queued), item("stopped", .idle), item("trash", .downloading),
            item("system", .queued, .system), item("wifi", .queued, .wifi), item("join", .processing), item("done", .completed), item("paused", .paused),
        ]
        let mine = Work.mine(all)
        XCTAssertEqual(mine.map(\.id), ["run", "next", "wifi", "join"])
        let w = Work(mine: mine, works: false, bytes: 5)
        XCTAssertEqual([w.busy, w.wifi, w.waits], [3, 1, 1])
        XCTAssertTrue(w.works, "joining is work")
        // One kept for Wi-Fi since yesterday is nobody's wait; one that stood still a moment ago is.
        let old = Work(mine: mine, works: false, bytes: 5, ran: ["run"])
        XCTAssertEqual([old.waits, old.later], [0, 1])
        let new = Work(mine: mine, works: false, bytes: 5, ran: ["run", "wifi"])
        XCTAssertEqual([new.waits, new.later], [1, 0])
    }

    /// A film is done, and a file that waits for Wi-Fi by the user's own choice doesn't keep the phone awake.
    func testWhatWaitsForLongDoesNotKeepTheTask() {
        var p = Phone()
        p.work.later = 1
        p.run(10)
        p.leave()
        p.run(60)
        p.work.busy = 0
        p.run(60)
        XCTAssertEqual(p.names, ["ask", "given", "finish.done"])
        XCTAssertEqual(p.told, [])
        XCTAssertLessThan(p.awake, 90)
    }

    /// "Only while Prism is open", chosen while a task runs: nothing more is asked for or kept.
    func testSwitchedOffInSettings() {
        var p = Phone()
        p.run(10)
        XCTAssertTrue(p.stay.given)
        p.stay.off()
        p.may = false
        p.leave()
        p.run(60)
        XCTAssertEqual(p.names, ["ask", "given"])
    }

    // ----- the progress for the system

    func testTheProgressNeverGoesBackAndAlwaysMoves() {
        var c = Course(), at: TimeInterval = 0, last: Int64 = 0
        func step(_ pieces: [Course.Piece], _ finished: Set<String> = []) {
            at += 5
            c.step(pieces, at: at) { finished.contains($0) }
            XCTAssertTrue(c.units > last || at == 5, "\(last) → \(c.units) at \(at)")
            XCTAssertLessThan(c.units, Course.whole)
            last = c.units
        }
        let gb: UInt64 = 1 << 30
        for i in 0...10 { step([.init(id: "a", done: UInt64(i) * gb / 10, size: gb)]) }
        XCTAssertEqual(c.part, 0.98, accuracy: 0.01)
        // The video is joined for three minutes, without a number.
        for _ in 0..<36 { step([.init(id: "a", done: gb, size: gb, joins: true)]) }
        XCTAssertLessThan(c.part, 1)
        // It ends, a bigger one begins: the bar waits for it and doesn't fall.
        step([.init(id: "b", done: 0, size: 8 * gb)], ["a"])
        let from = c.part
        for i in 0...8 { step([.init(id: "b", done: UInt64(i) * gb, size: 8 * gb)]) }
        XCTAssertGreaterThan(c.part, from + (1 - from) * 0.9)
        // Ten minutes without a connection, then many small ones one after another.
        for _ in 0..<120 { step([.init(id: "b", done: 8 * gb, size: 8 * gb)]) }
        for i in 0..<12 { step([.init(id: "c\(i)", done: 0, size: 1000)], ["b", "c\(i - 1)"]) }
    }

    func testTheProgressIsTheShareOfTheBytes() {
        var c = Course(), at: TimeInterval = 0
        let mb: UInt64 = 1 << 20
        for i in 0...50 {
            at += 1
            c.step([.init(id: "a", done: UInt64(i) * 10 * mb, size: 1000 * mb), .init(id: "b", done: UInt64(i) * 2 * mb, size: 200 * mb)], at: at) { _ in false }
        }
        XCTAssertEqual(c.part, 0.5, accuracy: 0.02)
        // One is paused: its rest isn't on the way any more, and what is done stays done.
        at += 1
        c.step([.init(id: "b", done: 102 * mb, size: 200 * mb)], at: at) { _ in false }
        XCTAssertGreaterThanOrEqual(c.part, 0.49)
        XCTAssertLessThan(c.part, 0.55)
    }

    func testItBeginsWhereTheDownloadIs() {
        var c = Course(), last: Int64 = 0
        let mb: UInt64 = 1 << 20
        for (i, done) in [UInt64(600), 700, 800, 900].enumerated() {
            c.step([.init(id: "a", done: done * mb, size: 1000 * mb)], at: TimeInterval(i)) { _ in false }
            XCTAssertEqual(c.part, Double(done) / 1000, accuracy: 0.02)
            XCTAssertGreaterThan(c.units, last)
            last = c.units
        }
        // Beside a file of which nobody knows the size it claims nothing.
        var d = Course()
        d.step([.init(id: "a", done: 600 * mb, size: 1000 * mb), .init(id: "b", done: 5 * mb, size: nil)], at: 0) { _ in false }
        XCTAssertEqual(d.part, 0)
    }

    func testAnUnknownSizeClaimsNothing() {
        var c = Course(), last: Int64 = 0
        for i in 0...60 {
            c.step([.init(id: "a", done: UInt64(i) * 5 << 20, size: nil)], at: TimeInterval(i)) { _ in false }
            XCTAssertTrue(c.units > last || i == 0)
            last = c.units
        }
        XCTAssertLessThan(c.part, 0.03, "a minute of who knows how many")
        // Another one ends beside it: that is still not most of the way.
        for (i, done) in [UInt64(0), 1 << 20].enumerated() {
            c.step([.init(id: "a", done: 400 << 20, size: nil), .init(id: "b", done: done, size: 90 << 20)], at: TimeInterval(61 + i)) { _ in false }
        }
        let was = c.part
        c.step([.init(id: "a", done: 410 << 20, size: nil)], at: 63) { $0 == "b" }
        XCTAssertLessThan(c.part, was + 0.01)
    }

    func testABiggerSizeOrANewStartDoesNotTurnItBack() {
        var c = Course(), last: Int64 = 0
        for (i, p) in [
            Course.Piece(id: "a", done: 0, size: nil), .init(id: "a", done: 50 << 20, size: nil), .init(id: "a", done: 60 << 20, size: 900 << 20),
            .init(id: "a", done: 0, size: 900 << 20), .init(id: "a", done: 10 << 20, size: nil, fraction: 0.4), .init(id: "a", done: 20 << 20, size: nil, fraction: 0.8),
        ].enumerated() {
            c.step([p], at: TimeInterval(i)) { _ in false }
            XCTAssertGreaterThanOrEqual(c.units, last)
            last = c.units
        }
        XCTAssertGreaterThan(last, 0)
    }

    // ----- the words

    @MainActor
    func testTheNotification() throws {
        let one = try XCTUnwrap(Notifier.words(.system, ["Film.mp4"], late: 0, hide: false))
        XCTAssertEqual(one.title, Background.paused)
        XCTAssertEqual(one.body, "Film.mp4\n" + t("Open Prism and it goes on."))
        let hidden = try XCTUnwrap(Notifier.words(.system, ["Film.mp4"], late: 0, hide: true))
        XCTAssertFalse(hidden.body.contains("Film"))
        XCTAssertNil(Notifier.words(.system, [], late: 0, hide: false), "the system has it all, and in time")
        XCTAssertNotNil(Notifier.words(.system, [], late: 1, hide: false))
        XCTAssertNotEqual(Notifier.words(.offline, ["a"], late: 0, hide: false)?.title, one.title)
        XCTAssertEqual(Notifier.words(.wifi).title, Notifier.words(.wifi, ["a"], late: 0, hide: false)?.title, "the lock screen says the same")
    }
}
