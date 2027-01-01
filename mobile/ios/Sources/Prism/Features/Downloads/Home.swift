import Foundation
import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// What the home screen remembers: how the list is sorted and filtered, what is picked in it, and
/// which finished downloads have lost their file. It outlives the screen itself.
@Observable
final class Home {
    static let shared = Home()

    var lens: ListLens { didSet { if lens.sort != oldValue.sort || lens.rises != oldValue.rises { save() } } }
    /// Finished downloads whose file isn't in its folder any more.
    private(set) var missing: Set<String> = []

    /// A download the list should scroll to. The list takes it and sets it back to nil.
    var wanted: String?

    /// The list of all downloads, from its beginning. `filter`: only these of them.
    func openAll(_ nav: Navigation, search: Bool = false, filter: ListFilter? = nil) {
        stop()
        lens.widen()
        lens.search = ""
        // Settings > General > Open on.
        lens.filter = filter ?? (search ? .all : first)
        nav.push(.downloads(search: search))
    }

    /// "Show": nothing may hide it.
    func reveal(_ id: String) {
        stop()
        lens.widen()
        lens.search = ""
        wanted = id
    }

    /// One more for every time the list should go to its beginning.
    private(set) var tops = 0

    /// The tab was tapped once more.
    func toBeginning() {
        stop()
        tops += 1
    }

    // ----- picking several

    private(set) var picking = false
    private(set) var picked: Set<String> = []
    /// A finger holds a row or goes over the rows and picks them; the list doesn't scroll meanwhile.
    private(set) var sweeping = false
    /// The rows as they stood when the finger began. The list keeps them so until it is up: what came
    /// to lie under a finger that is still would be picked too, and "Delete" would take it.
    private(set) var held: [String]?
    /// Picking has begun under a finger that is still down. The rows change for it when it is up.
    private(set) var still = false
    /// The rows look as they do for picking.
    var laid: Bool { picking && !still }
    /// How far a finger goes before it picks more than the row it holds; none is quite still.
    nonisolated static let slack: CGFloat = 12
    @ObservationIgnored private var anchor: String?
    @ObservationIgnored private var before: Set<String> = []
    /// The finger has gone further than `slack`.
    @ObservationIgnored private var gone = false
    @ObservationIgnored private var letGo = ContinuousClock.now - .seconds(10)

    init(keeps: Bool = true) {
        self.keeps = keeps
        var lens = ListLens()
        if keeps, let sort = UserDefaults.standard.string(forKey: Self.key).flatMap({ $0.split(separator: " ").first }).flatMap({ ListSort(rawValue: String($0)) }) {
            lens.sort = sort
            lens.rises = UserDefaults.standard.string(forKey: Self.key)?.hasSuffix(" up") ?? false
        }
        self.lens = lens
    }

    @ObservationIgnored private let keeps: Bool
    /// What the list of all downloads begins with (Settings > General > Open on).
    @ObservationIgnored var first = ListFilter.all
    private static let key = "downloads.sort"

    private func save() {
        guard keeps else { return }
        UserDefaults.standard.set(lens.sort.rawValue + (lens.rises ? " up" : ""), forKey: Self.key)
    }

    func start(picking id: String?) {
        picking = true
        picked = id.map { [$0] } ?? []
        anchor = id
    }

    func stop() {
        picking = false
        picked = []
        anchor = nil
        (sweeping, still, held) = (false, false, nil)
    }

    func toggle(_ id: String) {
        // The finger that has just picked the row by holding it was only lifted.
        guard !sweeping, ContinuousClock.now - letGo > .milliseconds(300) else { return }
        if picked.remove(id) == nil { picked.insert(id) }
        anchor = id
    }

    func pick(all ids: [String]) { picked = picked.isSuperset(of: ids) ? [] : Set(ids) }

    /// Holding a row picks it, and only it, however long; what the finger then goes over joins in.
    /// `order`: the rows of the list.
    func hold(_ id: String, among order: [String]) {
        guard !sweeping else { return }
        still = !picking
        if !picking { start(picking: id) } else { picked.insert(id) }
        anchor = id
        before = picked
        (held, gone) = (order, false)
        sweeping = true
        Haptics.shared.play(.hold)
    }

    /// The finger that holds has gone from one height to another; `row` knows what is there.
    func sweep(from: CGFloat, to y: CGFloat, row: (CGFloat) -> String?) {
        guard sweeping else { return }
        if abs(y - from) > Self.slack { gone = true }
        if gone, let id = row(y) { sweep(to: id) }
    }

    private func sweep(to id: String) {
        guard let order = held, let anchor, let a = order.firstIndex(of: anchor), let b = order.firstIndex(of: id) else { return }
        let now = before.union(order[min(a, b)...max(a, b)])
        if now != picked { picked = now }
    }

    func lifted() {
        guard sweeping else { return }
        (sweeping, held) = (false, nil)
        letGo = .now
        guard still else { return }
        still = false
        moved()
    }

    /// The finger held the row, but the list was moving under it and the gesture gave up. After a hold
    /// that was seen there is nothing left to do.
    func stayed(on id: String, among order: [String]) {
        guard !sweeping, ContinuousClock.now - letGo > .milliseconds(300) else { return }
        hold(id, among: order)
        lifted()
    }

    // ----- rows that have just moved

    /// The rows have just changed their places by themselves. A tap in this moment was meant for what
    /// stood there before, like the second one of a double tap on "Pause": it does nothing.
    private(set) var moving = false
    @ObservationIgnored private var rested = ContinuousClock.now
    nonisolated static let settles = Duration.milliseconds(350)
    /// How long the list surely answers after that.
    nonisolated static let answers = Duration.milliseconds(1650)

    /// Not again soon after it: where small files finish one after another, the list still has to answer.
    func moved() {
        guard !moving, .now >= rested else { return }
        moving = true
        Task {
            try? await Task.sleep(for: Self.settles)
            moving = false
            rested = .now + Self.answers
        }
    }

    /// What decides where a row stands.
    struct Order: Equatable {
        var lens: ListLens
        var open: [Bool]
        /// Under the prism, and in the list below it. Between them the same ones in the same order move too.
        var beams: [String]
        var rows: [String]

        /// Not when the user has asked for another order: then the next tap is meant for it.
        func moved(from old: Order) -> Bool {
            lens == old.lens && open == old.open && (beams != old.beams || rows != old.rows) && !(old.beams.isEmpty && old.rows.isEmpty)
        }
    }

    /// Those that are gone can't stay picked.
    func forget(notIn items: [Item]) {
        guard picking, !picked.isEmpty else { return }
        let left = picked.intersection(items.map(\.id))
        if left != picked { picked = left }
    }

    // ----- lost files

    func look(for store: PrismStore) async {
        guard let core = store.core else { return }
        let gone = Set(await core.missingFiles())
        if gone != missing { missing = gone }
        let said = try? await store.run { $0.listNotice() }
        if said != notice { notice = said }
    }

    /// The core found the list damaged and repaired it; it says so until it is closed.
    private(set) var notice: PrismCore.Notice?

    func close(noticeOf store: PrismStore) {
        notice = nil
        Task { try? await store.run { $0.listNoticeSeen() } }
    }

#if DEBUG || PRISM_GALLERY
    func show(missing: Set<String>) { self.missing = missing }
    func show(notice: PrismCore.Notice) { self.notice = notice }
#endif
}

extension AppSettings {
    /// "appearance.startView".
    nonisolated var startsUnfinished: Bool { value(at: "appearance", "startView") as? String == "unfinished" }

    /// A setting that has no field of its own here, by its path in the schema.
    nonisolated func value(at path: String...) -> Any? {
        var now = try? JSONSerialization.jsonObject(with: Data(json.utf8))
        for part in path { now = (now as? [String: Any])?[part] }
        return now
    }
}
