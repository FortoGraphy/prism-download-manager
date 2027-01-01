import Foundation
import PrismCore
import PrismShared

// Which downloads the list shows and in what order. The same rules as `visibleItems` of the PC
// (app/src/lib/store.ts), apart from the views; pure, so it can be tested.

/// The switch above the list.
nonisolated enum ListFilter: String, CaseIterable, Sendable, Codable {
    case all, unfinished, downloading, waiting, completed, failed, missing, trash

    /// The four above the list; none of them is a part of another one. The rest is behind the button.
    static let main: [ListFilter] = [.all, .unfinished, .completed, .trash]
    static let more: [ListFilter] = [.downloading, .waiting, .failed, .missing]

    var title: String {
        switch self {
        case .all: t("All")
        case .unfinished: t("Unfinished")
        case .downloading: t("Downloading")
        case .waiting: t("Waiting and paused")
        case .completed: t("Completed")
        case .failed: t("Failed")
        case .missing: t("Missing")
        case .trash: t("Trash")
        }
    }

    func takes(_ i: Item, missing: Set<String>) -> Bool {
        if self == .trash { return i.trashed }
        if i.trashed { return false }
        return switch self {
        case .all: true
        case .unfinished: i.status != .completed
        case .downloading: i.isRunning || i.hold == .system
        case .waiting: i.status != .completed && i.status != .failed && !i.isRunning && i.hold != .system
        case .completed: i.status == .completed
        case .failed: i.status == .failed
        case .missing: missing.contains(i.id)
        case .trash: true
        }
    }
}

/// What the list is sorted by; as the columns of the PC.
nonisolated enum ListSort: String, CaseIterable, Sendable, Codable {
    case added, name, size, status, progress, speed, eta, folder, category

    var title: String {
        switch self {
        case .added: t("Added")
        case .name: t("Name")
        case .size: t("Size")
        case .status: t("Status")
        case .progress: t("Progress")
        case .speed: t("Speed")
        case .eta: t("Time left")
        case .folder: t("Folder")
        case .category: t("Category")
        }
    }

    /// Names begin at A, numbers with the biggest one, and time left with what is done first.
    var risesFirst: Bool { self == .name || self == .folder || self == .category || self == .eta }

    /// It changes while something downloads.
    var isLive: Bool { self == .progress || self == .speed || self == .eta }
}

nonisolated struct ListLens: Equatable, Sendable {
    var filter = ListFilter.all
    /// Only downloads of this category.
    var category: String?
    /// Only this kind of files ("type-video"), and only this queue.
    var kind: String?
    var queue: String?
    var sort = ListSort.added
    var rises = false
    var search = ""

    /// Something besides the four main filters narrows the list.
    var isNarrow: Bool { category != nil || kind != nil || queue != nil || !ListFilter.main.contains(filter) }

    /// Everything again; the order stays.
    mutating func widen() { (filter, category, kind, queue) = (.all, nil, nil, nil) }
    /// Nothing is left out but by the search.
    var isWide: Bool { filter == .all && category == nil && kind == nil && queue == nil }

    /// The same one again turns the order round.
    mutating func sort(by new: ListSort) {
        rises = new == sort ? !rises : new.risesFirst
        sort = new
    }

    func shown(_ items: [Item], missing: Set<String> = [], progress: [String: Progress] = [:]) -> [Item] {
        let words = Self.plain(search).split(separator: " ")
        let found = items.filter { i in
            guard filter.takes(i, missing: missing), category == nil || i.category == category, kind == nil || i.tint == kind, queue == nil || i.queueId == queue else { return false }
            guard !words.isEmpty else { return true }
            let text = Self.plain([i.fileName, i.title, i.host, i.url, i.description].joined(separator: "\n"))
            return words.allSatisfy { text.contains($0) }
        }
        return ordered(found, progress)
    }

    private func ordered(_ items: [Item], _ progress: [String: Progress]) -> [Item] {
        switch sort {
        case .added: by(items) { $0.addedAt }
        case .size: by(items, known: { ($0.size ?? 0) > 0 }) { Double($0.size ?? 0) }
        case .status: by(items) { Self.rank($0.status) }
        case .progress: by(items) { $0.fraction(progress[$0.id]) ?? 0 }
        case .speed: by(items, known: { (progress[$0.id]?.speed ?? 0) > 0 }) { Double(progress[$0.id]?.speed ?? 0) }
        case .eta: by(items, known: { progress[$0.id]?.etaSecs != nil }) { Double(progress[$0.id]?.etaSecs ?? 0) }
        case .name: by(items) { Self.key($0.title) }
        case .folder: by(items) { Self.key($0.saveDir) }
        case .category: by(items) { $0.category }
        }
    }

    /// Equal ones: the newest first, so the order never jumps. Those whose value isn't known stand at the
    /// end, whichever way the list is turned.
    private func by<K: Comparable>(_ items: [Item], known: (Item) -> Bool = { _ in true }, _ key: (Item) -> K) -> [Item] {
        items.map { ($0, known($0), key($0)) }
            .sorted { a, b in
                if a.1 != b.1 { return a.1 }
                if a.1, a.2 != b.2 { return rises ? a.2 < b.2 : a.2 > b.2 }
                return sort == .added && rises ? Self.cameBefore(a.0, b.0) : Self.cameBefore(b.0, a.0)
            }
            .map(\.0)
    }

    /// Links added at once have the same time; their places say which of them the person gave first.
    static func cameBefore(_ a: Item, _ b: Item) -> Bool {
        if a.addedAt != b.addedAt { return a.addedAt < b.addedAt }
        return a.position != b.position ? a.position < b.position : a.id < b.id
    }

    /// What needs the user or happens now comes on top.
    private static func rank(_ s: Status) -> Int {
        switch s {
        case .failed: 8
        case .downloading: 7
        case .processing: 6
        case .connecting: 5
        case .retrying: 4
        case .queued: 3
        case .paused: 2
        case .idle: 1
        case .completed: 0
        }
    }

    /// "Žluťoučký" is found by "zlut".
    static func plain(_ s: String) -> String { s.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil) }

    /// "Part 9" stands before "Part 10".
    private struct Name: Comparable {
        let text: String
        static func < (a: Name, b: Name) -> Bool { a.text.localizedStandardCompare(b.text) == .orderedAscending }
        static func == (a: Name, b: Name) -> Bool { a.text == b.text }
    }

    private static func key(_ s: String) -> Name { Name(text: s) }
}

/// How many downloads each filter has.
nonisolated struct ListCounts: Equatable, Sendable {
    private(set) var by: [ListFilter: Int] = [:]
    private(set) var categories: [String: Int] = [:]
    private(set) var kinds: [String: Int] = [:]
    private(set) var queues: [String: Int] = [:]

    init(_ items: [Item] = [], missing: Set<String> = []) {
        for i in items {
            for f in ListFilter.allCases where f.takes(i, missing: missing) { by[f, default: 0] += 1 }
            guard !i.trashed else { continue }
            categories[i.category, default: 0] += 1
            kinds[i.tint, default: 0] += 1
            if let q = i.queueId, i.status != .completed { queues[q, default: 0] += 1 }
        }
    }

    subscript(_ f: ListFilter) -> Int { by[f] ?? 0 }

    /// The filters above the list: always the same three, so nothing moves under a finger, and the trash
    /// when there is something in it. The one in use stays, also when its last download has just gone.
    func offered(_ now: ListFilter) -> [ListFilter] {
        ListFilter.main.filter { $0 != .trash || $0 == now || self[$0] > 0 }
    }
}

/// What the Downloads screen shows under the prism, in the order in which it matters: what still runs,
/// what the user has to do something about, what waits by itself, and the last ones that are done.
nonisolated struct HomeParts: Equatable, Sendable {
    enum Part: String, CaseIterable, Sendable { case running, needs, waiting, recent }

    private(set) var running: [Item] = []
    private(set) var needs: [Item] = []
    private(set) var waiting: [Item] = []
    private(set) var recent: [Item] = []
    /// Those that only wait for Wi-Fi, when there are more: they have one row together.
    private(set) var wifi: [Item] = []
    /// What the part of those that don't run is called: by all that belong into it, also those out of sight.
    private(set) var heading = Heading.queued
    enum Heading: Sendable {
        case queued, paused, both

        var title: String {
            switch self {
            case .queued: t("Waiting")
            case .paused: t("Paused")
            case .both: t("Waiting and paused")
            }
        }
    }
    /// How many of a part there are when not all of them are here.
    private(set) var whole: [Part: Int] = [:]
    static let most = 5
    /// More than this of what runs, waits or needs the user would push the rest off the screen. One row
    /// less then, for the way to all of them.
    static let few = 4

    /// `beams`: those the prism shows already.
    init(_ items: [Item], beams: Set<String> = []) {
        for i in items where !i.trashed && !beams.contains(i.id) {
            switch i {
            case _ where i.needsUser: needs.append(i)
            case _ where i.status == .completed: recent.append(i)
            case _ where i.isRunning || i.hold == .system: running.append(i)
            default: waiting.append(i)
            }
        }
        needs.sort { Self.newer($0.lastTryAt ?? $0.addedAt, $1.lastTryAt ?? $1.addedAt, $0, $1) }
        // They go on where the beams end, which are in this order too.
        running.sort(by: ListLens.cameBefore)
        // Those of a queue as they will go, then what the user has stopped.
        let goes = { (i: Item) in i.status == .queued || i.hold != nil }
        heading = waiting.allSatisfy(goes) ? .queued : waiting.contains(where: goes) ? .both : .paused
        waiting.sort { a, b in
            let (x, y) = (goes(a), goes(b))
            if x != y { return x }
            if x, a.position != b.position { return a.position < b.position }
            return Self.newer(a.addedAt, b.addedAt, a, b)
        }
        recent.sort { Self.newer($0.finishedAt ?? $0.addedAt, $1.finishedAt ?? $1.addedAt, $0, $1) }
        recent = Array(recent.prefix(Self.most))
        let waits = needs.filter { $0.hold == .wifi }
        if waits.count > 1 {
            wifi = waits
            needs.removeAll { $0.hold == .wifi }
        }
        let one = wifi.isEmpty ? 0 : 1
        if needs.count + one > Self.few {
            whole[.needs] = needs.count + wifi.count
            needs = Array(needs.prefix(Self.few - 1 - one))
        }
        if running.count > Self.few { (whole[.running], running) = (running.count, Array(running.prefix(Self.few - 1))) }
        if waiting.count > Self.few { (whole[.waiting], waiting) = (waiting.count, Array(waiting.prefix(Self.few - 1))) }
    }

    private static func newer(_ x: Int64, _ y: Int64, _ a: Item, _ b: Item) -> Bool { x != y ? x > y : ListLens.cameBefore(b, a) }

    subscript(_ p: Part) -> [Item] {
        switch p {
        case .running: running
        case .needs: needs
        case .waiting: waiting
        case .recent: recent
        }
    }

    /// The rows from the top down.
    var rows: [Item] { Part.allCases.flatMap { self[$0] } }
}

extension Item {
    /// It stopped at something only the user can solve: an error, a yes to mobile data, a password.
    nonisolated var needsUser: Bool {
        if trashed { return false }
        if status == .failed { return true }
        if status == .completed { return archive?.state == .needsPassword }
        return hold == .wifi
    }
}
