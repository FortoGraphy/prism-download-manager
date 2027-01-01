import Foundation
import PrismCore

// When Prism may go on behind other apps, for how long, and what it says about it. Only numbers and
// decisions; `Background` does what comes out of here. Tested in BackgroundTests.
//
// What the system does (Apple's documentation and its engineers on developer.apple.com/forums):
// a continued task can only be asked for while Prism is on the screen; one whose progress stands
// still for about 30 s is ended (thread 808756), and the system then shows it as failed; opening the
// camera ends every one (thread 806668); an ended one never runs again.
//
// An app that plays isn't put to sleep, whatever happens to its task. With "Keep going with the
// screen off" Prism plays silence for that (`Silence`), and here it is worth the same as a task.

/// What there is to do right now.
nonisolated struct Work: Equatable, Sendable {
    /// Downloads that run, or begin by themselves in the next moment.
    var busy = 0
    /// Something without bytes to count: a page is read, a video joined or converted, files sent.
    var works = false
    /// Would go on by themselves, and wait: for a connection, for Wi-Fi, for the charger.
    var offline = 0
    var wifi = 0
    var power = 0
    /// The same, only for long already: that was the user's own choice, and nobody stays awake for it or
    /// says that it has stopped.
    var later = 0
    /// Every byte of the running ones. Only whether it changes counts.
    var bytes: UInt64 = 0
    /// Changes when something really came or was made (`Arrivals`).
    var came: UInt64 = 0
    /// Files the system has. Prism does nothing for them, and still not everything is downloaded.
    var system = 0

    var waits: Int { offline + wifi + power }
    var any: Bool { busy > 0 || works }

    /// What of the list Prism would go on with by itself. One the system has isn't Prism's matter now,
    /// and in a stopped queue nothing is `queued`.
    static func mine(_ items: [Item]) -> [Item] {
        items.filter { !$0.trashed && $0.hold != .system && ($0.status.isActive || $0.status == .queued) }
    }

    init() {}

    /// `ran`: those that ran a moment ago; nil: nobody knows.
    init(mine: [Item], works: Bool, bytes: UInt64, came: UInt64 = 0, system: Int = 0, ran: Set<String>? = nil) {
        for i in mine {
            switch i.hold {
            case .offline: offline += 1
            case .wifi where ran?.contains(i.id) == false, .power where ran?.contains(i.id) == false: later += 1
            case .wifi: wifi += 1
            case .power: power += 1
            default:
                busy += 1
                if i.status == .processing { self.works = true }
            }
        }
        if works { self.works = true }
        self.bytes = bytes
        self.came = came
        self.system = system
    }
}

/// Whether anything really comes. `Work.bytes` can't tell for long: with many silent servers another one is asked
/// all the time, and its download brings along what it had before.
nonisolated struct Arrivals {
    struct Part: Equatable, Sendable {
        var id: String
        /// Bytes, or the share that is done.
        var done: Double
        /// It runs and has its answer. Until then this number can change without a single byte.
        var runs = true
    }

    /// One more with every look that found something new.
    private(set) var count: UInt64 = 0
    private var last: [String: Part] = [:]

    /// `finished`: those that aren't among the parts any more and are completed.
    mutating func look(_ parts: [Part], finished: (String) -> Bool) {
        let now = Dictionary(parts.map { ($0.id, $0) }) { $1 }
        let more = now.values.contains { p in last[p.id].map { $0.runs && p.done > $0.done } ?? false }
        if more || last.keys.contains(where: { now[$0] == nil && finished($0) }) { count &+= 1 }
        last = now
    }

    /// Bytes of downloads and of what is sent, and the way of what is joined or converted here: that needs no
    /// server and has an end.
    static func parts(_ mine: [Item], _ progress: (String) -> Progress?, jobs: [MediaJob] = [], sent: [Transfer] = []) -> [Part] {
        var parts: [Part] = []
        for i in mine {
            let p = progress(i.id), status = p?.status ?? i.status
            let runs = i.hold == nil && status.isActive && status != .connecting
            parts.append(Part(id: i.id, done: Double(p?.downloaded ?? i.downloaded), runs: runs))
            if let f = p?.fraction { parts.append(Part(id: i.id + " part", done: f, runs: runs)) }
        }
        // Each try to make it smaller begins anew.
        for j in jobs { if let f = j.progress { parts.append(Part(id: j.id, done: Double(j.attempt) + f, runs: j.state == .running)) } }
        for t in sent { parts.append(Part(id: t.id, done: Double(t.done))) }
        return parts
    }
}

/// Whether to ask the system for time, keep it, give it back, and tell the user.
nonisolated struct Stay {
    /// Why Prism doesn't go on.
    enum Reason: String, Sendable {
        /// Nothing is left to do.
        case done
        /// Nothing is left for Prism, and the system still downloads the files it has.
        case handed
        case offline, wifi, power
        /// It runs, but nothing has come for long: a server that doesn't answer, a torrent without peers.
        case still
        /// The system ended the task, or its short time after leaving is over.
        case system
    }

    enum Act: Equatable, Sendable {
        /// Ask for a continued task.
        case ask
        /// The request is of no use any more, or waits too long.
        case withdraw
        /// Plain files go to the system.
        case handOver
        /// One notification, when something of the user's really stopped.
        case tell(Reason)
        /// Give back what keeps Prism awake: the task and the silence. Always the last one: after it the
        /// system puts Prism to sleep.
        case finish(Reason)
    }

    enum Phase: Equatable, Sendable { case none, asked(TimeInterval), given(TimeInterval) }

    enum Sound: Equatable, Sendable {
        /// Not its time: Prism is on the screen, nothing is left to do, or the setting is off.
        case none
        /// Its time. It isn't to be tried before this moment.
        case wanted(TimeInterval)
        case plays
        /// Over, because nothing came for `ceiling`; with the next bytes it is its time again. `came` of then.
        case dry(UInt64)
    }

    /// Nothing has really come for this long (`Work.came`): the silence ends, whatever is being asked for.
    /// `patience` can't see to it alone: each new question looks like something new.
    static let ceiling: TimeInterval = 1200
    /// One download ends and the next begins; a page was read and its file starts.
    static let settle: TimeInterval = 6
    /// Nothing has come for this long: from now it counts as waiting.
    static let quiet: TimeInterval = 15
    /// What ran this shortly before the leaving was running for the user, also when it waits just now.
    static let recent: TimeInterval = 60
    /// A request that waits in the system's queue is asked again.
    static let queued: TimeInterval = 60
    /// After the first, second, third and every other refusal: of a task while Prism is on the screen, of the
    /// sound while it runs.
    static let again: [TimeInterval] = [5, 15, 30, 60]

    /// How long Prism stays awake behind other apps only to wait. Awake it costs little (nothing moves, one look every
    /// 5 s), asleep it can't notice that the wait is over. Five minutes cover a lift, a tunnel, a
    /// router that restarts and the way from Wi-Fi to mobile data; whoever is offline longer is so for
    /// an unknown time. Wi-Fi alone is missing after leaving home, for hours: two minutes are for its
    /// edge. The battery is to be saved, so there only a charger that slipped out counts.
    static func patience(_ why: Reason) -> TimeInterval {
        switch why {
        case .offline, .still: 300
        case .wifi: 120
        case .power: 15
        case .done, .handed, .system: 0
        }
    }

    private(set) var phase = Phase.none
    private(set) var sound = Sound.none
    private(set) var away = false
    /// Said since the last leaving.
    private(set) var told = false
    /// The user expects something to go on: it ran since the last leaving or just before it, or it waits
    /// for a connection. What waits for Wi-Fi or the charger for long was their own choice.
    private(set) var owed = false
    /// Seconds of waiting since the leaving; on the screen Prism runs anyway. Those that bring something
    /// take them back, so a connection that only flickers doesn't keep the phone awake for ever.
    private(set) var waited: TimeInterval = 0
    /// Seconds since something really came, without those on the screen or asleep.
    private var dry: TimeInterval = 0
    /// This outage was told about. Whoever looks into Prism during it isn't told again.
    private var reported = false
    private var ranAt = -TimeInterval.infinity
    /// The system says no in a way that another try doesn't change.
    private(set) var never = false
    private var tries = 0
    private var next: TimeInterval = 0
    private var mute = 0
    private var last: TimeInterval?
    private var idle: TimeInterval?
    private var moved: TimeInterval = 0
    private var before = Work()
    /// Something the user has just shared is on its way into the list.
    private var expected: TimeInterval = 0

    var given: Bool { if case .given = phase { true } else { false } }
    var asked: Bool { if case .asked = phase { true } else { false } }
    var plays: Bool { sound == .plays }
    var dried: Bool { if case .dry = sound { true } else { false } }
    /// Prism runs on behind other apps for as long as it wants.
    var awake: Bool { given || plays }

    /// `may`: the settings, the system's version and the signature let Prism ask at all.
    mutating func look(_ w: Work, at now: TimeInterval, may: Bool) -> [Act] {
        // Asleep the clock went on, and that wasn't waiting.
        let passed = min(max(0, now - (last ?? now)), 15)
        last = now
        let more = w.busy > before.busy
        if w.works || w.bytes != before.bytes || more || w.any && !before.any { moved = now }
        if w.came != before.came { dry = 0 } else if away { dry += passed }
        before = w
        let why = reason(w, now)
        if why != nil { waited += away ? passed : 0 } else if w.any { waited = max(0, waited - passed) }
        if w.any { (owed, reported, ranAt) = (true, false, now) }
        idle = w.any || w.waits > 0 || now < expected ? nil : idle ?? now
        let over = idle.map { now - $0 >= Self.settle } ?? false

        if awake {
            if over { return end(w.system > 0 ? .handed : .done) }
            if let why, waited >= Self.patience(why) { return end(why) }
        }
        if plays, dry >= Self.ceiling {
            let acts = end(why ?? .still)
            sound = .dry(w.came)
            return acts
        }
        switch phase {
        case .given: break
        case .asked(let since):
            if over {
                phase = .none
                return [.withdraw]
            }
            if !away, now - since >= Self.queued {
                phase = .asked(now)
                return [.withdraw, .ask]
            }
        case .none:
            guard may, !away, !never else { return [] }
            // A new download is worth another try soon.
            if more { next = min(next, now + 2) }
            guard now >= next, w.any && why == nil || now < expected else { return [] }
            return ask(now)
        }
        return []
    }

    /// The first thing in the moment of leaving. `sound`: the setting wants Prism to play from now on; what
    /// came of it has to be known before `leaving`.
    mutating func leaves(_ w: Work, at now: TimeInterval, sound: Bool) {
        owed = w.any || now - ranAt < Self.recent || w.offline > 0 && !reported
        if sound, !plays { (self.sound, mute) = (.wanted(now), 0) }
    }

    /// The user leaves in this moment: the last one the system takes a request in, and the last
    /// one in which files given to the system count as given on the screen.
    /// `plain`: how many of those that run or wait for a connection the system can take. `offers`: there
    /// is something to offer it. `soon`: the bytes of all are here in seconds.
    mutating func leaving(_ w: Work, plain: Int, offers: Bool, soon: Bool, at now: TimeInterval, may: Bool) -> [Act] {
        // After its last byte a video is still joined, and that can take minutes; a plain file is done.
        guard !given, w.any || w.waits > 0 || now < expected, !soon || plain < w.busy else { return [] }
        var acts: [Act] = []
        // The connection can be back in a minute, and later nobody can ask any more.
        if may, !never, !asked, w.busy + w.offline > plain || w.works || now < expected { acts += ask(now) }
        if offers, !soon { acts.append(.handOver) }
        return acts
    }

    /// Whether to begin playing now. Once the user was told that everything has stopped, only for what
    /// runs again.
    func wantsSound(_ w: Work, at now: TimeInterval) -> Bool {
        switch sound {
        case .none, .plays: false
        case .dry(let came): w.any && w.came != came
        case .wanted(let from): now >= from && (dry < Self.ceiling || w.came != before.came) && (w.any || !told && worth(w, at: now))
        }
    }

    /// It plays: Prism runs on, and what was said about stopping isn't true any more.
    mutating func played(at now: TimeInterval) { (sound, mute, told, waited, moved, last) = (.plays, 0, false, 0, now, now) }

    /// It couldn't be started, or somebody took it away: a call, an alarm. Tried again while Prism runs.
    mutating func silenced(at now: TimeInterval) {
        guard sound != .none else { return }
        sound = .wanted(now + Self.again[min(mute, Self.again.count - 1)])
        mute += 1
    }

    /// The call or the alarm is over.
    mutating func quietAgain(at now: TimeInterval) {
        guard case .wanted = sound else { return }
        (sound, mute, told) = (.wanted(now), 0, false)
    }

    /// Prism isn't on the screen any more, or the system has started it behind other apps.
    mutating func left(at now: TimeInterval) {
        guard !away else { return }
        (away, waited, moved) = (true, 0, now)
    }

    /// Whether the short time every app gets after leaving is worth using: something runs, or waits and
    /// may go on, or has just ended and the next one begins.
    func worth(_ w: Work, at now: TimeInterval) -> Bool {
        w.any || w.offline > 0 || w.waits > 0 && owed || now < expected || now - ranAt < Self.settle
    }

    /// The files have gone to the system, or Prism is put to sleep. A request nobody needs any more would
    /// only wake it, and show a task that has nothing to do.
    mutating func unneeded(_ w: Work, at now: TimeInterval) -> [Act] {
        guard asked, !w.any, w.waits == 0, now >= expected else { return [] }
        phase = .none
        return [.withdraw]
    }

    /// The system has woken Prism for a short while. False when Prism runs anyway: that while is of no use
    /// then, and its end must not stop anything or give anything away.
    func wakes(onScreen: Bool) -> Bool { !onScreen && !awake }

    /// That short while is over; `cut`: before everything was done.
    func wakeOver(cut: Bool) -> [Act] { cut && away && !awake ? [.handOver] : [] }

    mutating func came(at now: TimeInterval) {
        (away, told, owed, never, tries, next, waited, moved, sound) = (false, false, false, false, 0, now, 0, now, .none)
        dry = 0
        // The clock went on while Prism slept.
        last = now
    }

    mutating func expect(at now: TimeInterval) { expected = now + 20 }

    /// Settings don't want it any more: whatever was asked for or given is over.
    mutating func off() { (phase, sound) = (.none, .none) }

    /// The system gives the task, perhaps long after the leaving: from its queue.
    mutating func given(_ w: Work, at now: TimeInterval) -> [Act] {
        tries = 0
        // The files went to the system in the moment of leaving. It goes on with them by itself, and a
        // task with nothing to do would only call them finished.
        if !w.any, w.waits == 0, w.system > 0, now >= expected {
            phase = .none
            return [.finish(.handed)]
        }
        phase = .given(now)
        // What was said about stopping isn't true any more, and the next time it is news again. Prism may
        // have slept since the last look, and that wasn't waiting.
        (told, waited, moved, last) = (false, 0, now, now)
        return []
    }

    /// `never`: the identifier isn't permitted, or background work is off in the system.
    mutating func refused(never: Bool, at now: TimeInterval) {
        phase = .none
        self.never = never
        next = now + Self.again[min(tries, Self.again.count - 1)]
        tries += 1
    }

    /// The system ended the task, or the user pressed Stop on it; it doesn't say which. While Prism plays
    /// nothing stops with it.
    mutating func ended(at now: TimeInterval) -> [Act] {
        phase = .none
        next = now + Self.again[1]
        return away && !plays ? [.handOver] : []
    }

    /// The short time every app gets after leaving is over, and there is no task.
    mutating func timeOver(_ w: Work, at now: TimeInterval) -> [Act] {
        guard away, !awake else { return [] }
        return [.handOver] + tell(reason(w, now) ?? .system)
    }

    /// Why nothing comes, nil when something does.
    func reason(_ w: Work, _ now: TimeInterval) -> Reason? {
        if w.works { return nil }
        if w.busy > 0 { return now - moved >= Self.quiet ? .still : nil }
        return w.offline > 0 ? .offline : w.wifi > 0 ? .wifi : w.power > 0 ? .power : nil
    }

    private mutating func ask(_ now: TimeInterval) -> [Act] {
        phase = .asked(now)
        waited = 0
        return [.ask]
    }

    private mutating func end(_ why: Reason) -> [Act] {
        sound = .none
        let done = [.done, .handed].contains(why)
        // While it plays, a request can still wait in the system's queue. When something is left, it stays
        // there: the task may come when the connection is back.
        let useless = asked && done
        if given || useless { phase = .none }
        return (useless ? [.withdraw] : []) + (away && !done ? [.handOver] + tell(why) : []) + [.finish(why)]
    }

    /// Once for every leaving, and only about what the user expects to go on.
    private mutating func tell(_ why: Reason) -> [Act] {
        guard owed, !told else { return [] }
        told = true
        if why == .offline { reported = true }
        return [.tell(why)]
    }
}

/// How far a continued task is, for the system. What it hears never goes back: when a download ends,
/// its part stays done, and a new one only makes the rest of the way longer.
///
/// `part` is the way behind us. Every step goes through as much of the way ahead as the bytes that came
/// are of all that were missing; with nothing new on the way that is exactly the share of the bytes.
/// While Prism only waits, joins a video or reads a page there are none to count, and a file whose size
/// the server doesn't tell has no share either. Then it moves by a hair: as slowly as a download of an
/// hour, because the system ends a task that stands still.
nonisolated struct Course {
    struct Piece: Equatable, Sendable {
        var id: String
        var done: UInt64
        var size: UInt64?
        /// 0…1 when the core knows only that (a part of a video, joining).
        var fraction: Double?
        /// All its bytes are here and it is being put together.
        var joins = false
    }

    static let whole: Int64 = 1_000_000_000
    /// Of the way ahead, in a second.
    static let hair = 0.0003

    private(set) var part = 0.0
    /// For the system, out of `whole`. More with every step, and never all of it: that says `finish`.
    private(set) var units: Int64 = 0
    /// What was missing of each at the last step, in bytes.
    private var missing: [String: Double] = [:]
    private var last: TimeInterval?

    /// `finished`: those that aren't among the pieces any more and are completed, not paused or deleted.
    mutating func step(_ pieces: [Piece], at now: TimeInterval, finished: (String) -> Bool) {
        let passed = min(max(0, now - (last ?? now)), 15), first = last == nil
        last = now
        var came = 0.0, ahead = 0.0, unknown = false, next: [String: Double] = [:]
        for p in pieces {
            guard let rest = Self.rest(p) else {
                unknown = true
                continue
            }
            next[p.id] = rest
            ahead += rest
            if let was = missing[p.id] { came += max(0, was - rest) }
        }
        for (id, was) in missing where next[id] == nil && finished(id) { came += was }
        missing = next
        // What was here before the task began counts too, so that the system says the same as Prism.
        if first, !unknown, ahead > 0 {
            let here = pieces.reduce(0.0) { $0 + Double($1.done) }
            part = here / (here + ahead)
        }
        // With nothing ahead the task is nearly over; if something new does come, there is still a way for it.
        let share = came == 0 ? 0 : ahead > 0 ? came / (came + ahead) : unknown ? 0 : 0.8
        part += (1 - part) * max(share, Self.hair * passed)
        units = min(Self.whole - 1, max(units + (passed > 0 || came > 0 ? 1 : 0), Int64(part * Double(Self.whole))))
    }

    /// What is missing of one. After its last byte a file is still checked, joined and put in its
    /// place: a fiftieth of the way. Nil when nobody knows.
    private static func rest(_ p: Piece) -> Double? {
        let done = Double(p.done)
        let f = p.fraction.map { min(1, max(0, $0)) }
        let size: Double
        if let all = p.size {
            size = Double(all)
        } else if p.joins {
            size = done
        } else if let f, f > 0.01, done > 0 {
            size = done / f
        } else {
            return nil
        }
        let tail = max(size / 50, 1_048_576)
        return p.joins ? tail * (1 - (f ?? 0)) : max(0, size - done) + tail
    }
}
