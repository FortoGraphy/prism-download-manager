import PrismCore
import PrismShared
import SwiftUI

// How a download is shown: the same rules as app/src/lib/present.ts.

extension Status {
    /// Something happens with it right now.
    nonisolated var isActive: Bool {
        switch self {
        case .connecting, .downloading, .retrying, .processing: true
        default: false
        }
    }

    nonisolated var canPause: Bool { isActive || self == .queued }
    nonisolated var canStart: Bool { self == .idle || self == .paused || self == .failed }
}

/// The name, icon and colour of a state.
nonisolated struct StatusLook: Equatable, Sendable {
    var title: String
    var icon: String
    var tone: Tone
}

extension Item {
    nonisolated var isRunning: Bool { status.isActive && hold == nil && !trashed }

    /// The title of a video, else the file's name. What came by Prism Send has the sender there.
    nonisolated var title: String { kind == .received ? fileName : media?.title.flatMap { $0.isEmpty ? nil : $0 } ?? fileName }

    nonisolated func look(_ p: Progress? = nil) -> StatusLook {
        if let hold, status != .completed, status != .failed {
            switch hold {
            case .offline: return StatusLook(title: t("Waiting for a connection"), icon: "status-waiting", tone: .warning)
            case .wifi: return StatusLook(title: t("Waiting for Wi-Fi"), icon: "wifi", tone: .warning)
            case .power: return StatusLook(title: t("Waiting because of the battery"), icon: "status-waiting", tone: .warning)
            case .system: return StatusLook(title: t("The system is downloading it"), icon: "status-downloading", tone: .info)
            }
        }
        switch p?.status ?? status {
        // Nobody knows yet what the link leads to. The slip says the same.
        case .connecting where downloaded == 0 && p?.downloaded ?? 0 == 0 && kind == .video: return StatusLook(title: t("Finding the video…"), icon: "status-waiting", tone: .accent)
        case .connecting where downloaded == 0 && p?.downloaded ?? 0 == 0 && (p?.size ?? size) == nil: return StatusLook(title: t("Finding out what it is…"), icon: "status-waiting", tone: .accent)
        case .idle: return StatusLook(title: t("Stopped"), icon: "status-paused", tone: .neutral)
        case .queued: return StatusLook(title: t("Queued"), icon: "status-queued", tone: .neutral)
        case .connecting: return StatusLook(title: t("Connecting"), icon: "status-waiting", tone: .accent)
        case .downloading: return StatusLook(title: t("Downloading"), icon: "status-downloading", tone: .accent)
        case .retrying: return StatusLook(title: t("Retrying"), icon: "status-waiting", tone: .warning)
        case .paused: return StatusLook(title: t("Paused"), icon: "status-paused", tone: .warning)
        case .processing: return StatusLook(title: t("Processing"), icon: "status-merging", tone: .info)
        case .completed: return StatusLook(title: t("Completed"), icon: "status-completed", tone: .success)
        case .failed: return StatusLook(title: t("Failed"), icon: "status-error", tone: .danger)
        }
    }

    /// 0…1, or nil when the size isn't known.
    nonisolated func fraction(_ p: Progress?) -> Double? {
        if status == .completed { return 1 }
        // All its bytes are here and it is being put together: how far that is only the core knows. At its
        // very beginning and end that says nothing: "100 %" would stand there and nothing would be done.
        let puts = (p?.status ?? status) == .processing
        if let f = p?.fraction { return puts && (f < 0.005 || f > 0.995) ? nil : min(1, max(0, f)) }
        if puts { return nil }
        guard let total = p?.size ?? size, total > 0 else { return nil }
        return min(1, Double(p?.downloaded ?? downloaded) / Double(total))
    }

    /// Only a link so far: it is being read, or it waits for the connection, and nobody knows what it leads
    /// to. It has no file, so there is nothing about it to pause, to name or to move; it can only go.
    nonisolated var isLink: Bool { path.isEmpty && position == .max && status != .completed && !trashed }

    /// The row's second line: "45 % · 12,4 z 27,0 MB · 3,2 MB/s · zbývá 4 min". `at`: `Progress.said`.
    nonisolated func facts(_ p: Progress?, at now: Date? = .now) -> String {
        let done = p?.downloaded ?? downloaded
        let total = p?.fraction == nil ? p?.size ?? size : nil
        switch status {
        case .completed: return Format.line(Format.bytes(size ?? done), Format.date(finishedAt ?? addedAt))
        case .failed: return error.map { t($0) } ?? look().title
        case _ where hold == .system: return Format.line(look().title, p == nil ? nil : fraction(p).map { Format.percent($0) }, amount(done, total))
        case _ where hold != nil: return Format.line(look().title, amount(done, total))
        case .downloading, .retrying, .connecting, .processing:
            let speed = p.map(\.speed).flatMap { $0 > 0 ? Format.speed($0) : nil }
            let left = p?.etaSecs.map { t("{time} left", ["time": Format.eta($0)]) }
            let state = p?.said(now) ?? (speed == nil ? look(p).title : nil)
            return Format.line(fraction(p).map { Format.percent($0) }, amount(done, total), state, speed, left)
        default: return Format.line(look().title, amount(done, total))
        }
    }

    /// The same in pieces while it runs, for a line that has to fit; nil: `facts` says it as it is.
    nonisolated func pieces(_ p: Progress?, at now: Date? = .now) -> Pieces? {
        guard hold == nil else { return nil }
        switch status {
        case .downloading, .retrying, .connecting, .processing:
            let speed = p.map(\.speed).flatMap { $0 > 0 ? Format.speed($0) : nil }
            return Pieces(
                percent: fraction(p).map { Format.percent($0) }, amount: (p?.status ?? status) == .processing ? nil : amount(p), state: p?.said(now) ?? (speed == nil ? look(p).title : nil),
                speed: speed, left: p?.etaSecs.map { Format.eta($0) }
            )
        default: return nil
        }
    }

    /// "12,4 z 27,0 MB", or what is here when the size isn't known.
    nonisolated func amount(_ p: Progress?) -> String? { amount(p?.downloaded ?? downloaded, p?.fraction == nil ? p?.size ?? size : nil) }

    private nonisolated func amount(_ done: UInt64, _ total: UInt64?) -> String? {
        guard let total else { return done > 0 ? Format.bytes(done) : nil }
        return done == 0 ? Format.bytes(total) : Format.bytes(done, of: total)
    }

    /// The whole row as one sentence for VoiceOver. No seconds: they would be old when it gets to them.
    nonisolated func spoken(_ p: Progress?) -> String {
        [title, status == .failed ? look().title : nil, facts(p, at: nil)].compactMap { $0 }.joined(separator: ", ")
    }

    /// The one button on its row.
    nonisolated var mainAction: MainAction {
        if trashed { return .restore }
        if status == .completed { return .open }
        if status == .failed { return .retry }
        // It waits by itself, and the core has nothing to stop.
        if isLink, hold != nil { return .remove }
        if hold != nil || status.canPause { return .pause }
        return .start
    }
}

extension [Item] {
    /// Their size together; nil when one of them doesn't say.
    nonisolated var totalSize: String? {
        guard !isEmpty, allSatisfy({ $0.size != nil }) else { return nil }
        return Format.bytes(reduce(0) { $0 + ($1.size ?? 0) })
    }
}

nonisolated extension PrismCore.Progress {
    /// It waits for its next try, and it is known when that comes.
    var counts: Bool { status == .retrying && nextTryAt != nil && detail?.key == Self.again }
    private static let again = tk("Trying again in {secs} s")

    /// Whole seconds until the next try, never less than one. nil: it is being tried now, or nobody knows.
    func wait(_ now: Date) -> Int? {
        guard counts, let nextTryAt else { return nil }
        let left = Double(nextTryAt) / 1000 - now.timeIntervalSince1970
        guard left > 0 else { return nil }
        // Longer than the core has said it waits: somebody has set the clock back. Then its own number.
        return Int(max(1, min(left.rounded(.up), detail?.args["secs"].flatMap { Double($0) } ?? 3600)))
    }

    /// What the core says about it. The seconds until the next try are counted here (`Counting`); without
    /// `now`, or while it is being tried, there are none, and the word of its state is enough.
    func said(_ now: Date?) -> String? {
        guard let detail else { return nil }
        guard detail.key == Self.again else { return t(detail) }
        return now.flatMap(wait).map { t("Trying again in {secs} s", ["secs": $0]) }
    }
}

/// The second line of a running download: how far, how much, what it does, how fast and how long still.
nonisolated struct Pieces: Equatable, Sendable {
    var percent, amount, state, speed, left: String?

    /// From the whole line to the shortest one: first the amount goes, then the time.
    var lines: [String] {
        let all = [
            Format.line(percent, amount, state, speed, left), Format.line(percent, state, speed, left), Format.line(percent, state, speed), state ?? Format.line(percent, speed),
        ]
        return all.enumerated().filter { n, s in !s.isEmpty && !all[..<n].contains(s) }.map(\.element)
    }
}

nonisolated enum MainAction: Equatable, Sendable {
    case pause, start, retry, open, restore, remove

    var icon: String {
        switch self {
        case .pause: "pause"
        case .start: "play"
        case .retry: "retry"
        case .open: "open-file"
        case .restore: "restore"
        case .remove: "close"
        }
    }

    var title: String {
        switch self {
        case .pause: t("Pause")
        case .start: t("Resume")
        case .retry: t("Try again")
        case .open: t("Open")
        case .restore: t("Restore")
        case .remove: t("Delete")
        }
    }
}

/// Built-in categories and queues have English names in the core.
nonisolated func displayName(_ name: String) -> String {
    let own: Set = [
        tk("Video"), tk("Music"), tk("Documents"), tk("Programs"), tk("Compressed"), tk("Images"), tk("Other"),
        tk("Main queue"), tk("One at a time"),
    ]
    return own.contains(name) ? t(key: name) : name
}

/// The prism and its beams in one sentence: "Downloading 3 files, 25.3 MB/s".
nonisolated func spokenActivity(_ a: Activity) -> String {
    guard a.downloading > 0 else { return t("Nothing is downloading") }
    let speed = a.speed > 0 ? Format.speed(a.speed) : nil
    return [t("Downloading {count} files", ["count": a.downloading]), speed].compactMap { $0 }.joined(separator: ", ")
}
