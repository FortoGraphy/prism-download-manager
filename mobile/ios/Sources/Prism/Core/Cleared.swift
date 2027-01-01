import Foundation
import Observation
import PrismCore

/// Lists the user has cleared, and what they have deleted in Settings, and can still have back. They are
/// gone at once; the core forgets them when the offer of Undo is over, or when Prism leaves the screen.
/// As with deleted files (`FileBin`), nothing is asked first.
@Observable
final class Cleared {
    static let shared = Cleared()

    enum What: Hashable {
        case watched, searches, sent, statistics, category(String), queue(String)

        /// One line of a list of the core. It stays away until that list has come without it.
        var row: Bool {
            switch self {
            case .category, .queue: true
            default: false
            }
        }
    }

    /// What no screen shows now.
    private(set) var hidden: Set<What> = []
    /// One more every time something is really gone.
    private(set) var rounds = 0
    @ObservationIgnored private var waiting: [What: (turn: Int, clear: () async throws -> Void)] = [:]
    @ObservationIgnored private var turn = 0

    func clear(_ what: What, _ words: String, _ notices: Notices, seconds: Double = FileBin.seconds, _ clear: @escaping () async throws -> Void) {
        turn += 1
        let mine = turn
        hidden.insert(what)
        waiting[what] = (mine, clear)
        // As long as the offer stands, which is longer for who listens to the screen, and a little more: a tap
        // in its last moment still counts.
        let rest = Notices.time(seconds) + 0.4
        notices.undo(words, seconds: seconds, refused: { [weak self] in self?.end(what, mine, notices) }) { [weak self] in self?.undo(what, mine) }
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(rest))
            self?.end(what, mine, notices)
        }
    }

    private func undo(_ what: What, _ turn: Int) {
        guard waiting[what]?.turn == turn else { return }
        waiting[what] = nil
        hidden.remove(what)
    }

    @discardableResult
    private func end(_ what: What, _ turn: Int, _ notices: Notices?) -> Task<Void, Never>? {
        guard let one = waiting[what], one.turn == turn else { return nil }
        waiting[what] = nil
        return Task {
            do {
                try await one.clear()
                // Not for ever: a backup can bring the same one back.
                if what.row { Task { try? await Task.sleep(for: .seconds(1)); hidden.remove(what) } } else { hidden.remove(what) }
            } catch {
                notices?.fail(error)
                hidden.remove(what)
            }
            rounds += 1
        }
    }

    /// All of it now for good.
    func finish() -> Task<Void, Never>? {
        let all = waiting.compactMap { end($0.key, $0.value.turn, nil) }
        return all.isEmpty ? nil : Task { for t in all { await t.value } }
    }
}

extension PrismStore {
    /// Those the user can choose from: not what was deleted and can only still come back.
    var openCategories: [Category] { Cleared.shared.hidden.isEmpty ? categories : categories.filter { !Cleared.shared.hidden.contains(.category($0.id)) } }
    var openQueues: [PrismCore.Queue] { Cleared.shared.hidden.isEmpty ? queues : queues.filter { !Cleared.shared.hidden.contains(.queue($0.id)) } }
}
