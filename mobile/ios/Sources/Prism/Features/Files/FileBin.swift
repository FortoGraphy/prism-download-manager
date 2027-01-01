import Foundation
import PrismCore
import PrismShared
import SwiftUI

/// Files the user has deleted and can still have back. Every list is without them at once; the phone
/// loses them when the offer of Undo is over: after some seconds, when it is put away, with the next
/// deleting, or when Prism leaves the screen. It doesn't hang on any screen. If iOS ends Prism before
/// that, the files are simply in the list again: nothing gets lost.
@Observable
final class FileBin {
    static let shared = FileBin()

    /// How long there is a way back.
    nonisolated static let seconds = 6.0

    /// What no list shows: the files that wait, and those being deleted right now.
    private(set) var files: [LibraryFile] = []
    /// One more every time some are really gone; what counted them has to count again.
    private(set) var rounds = 0
    /// The last ones that came back, for a screen that had them open.
    private(set) var back: [LibraryFile] = []

    /// Really deletes them, and says it when it can't.
    @ObservationIgnored var delete: ([LibraryFile]) async -> Void = { _ in }
    /// After that.
    @ObservationIgnored var done: () async -> Void = {}

    @ObservationIgnored private var waiting: [LibraryFile] = []
    /// Takes the offer of Undo away.
    @ObservationIgnored private var closed: () -> Void = {}
    @ObservationIgnored private var turn = 0
    @ObservationIgnored private var timer: Task<Void, Never>?
    @ObservationIgnored private var last: Task<Void, Never>?

    /// Those from before can't come back any more. Returns the number `undo` wants.
    func put(_ new: [LibraryFile], for seconds: Double = FileBin.seconds, closed: @escaping () -> Void = {}) -> Int {
        finish()
        turn += 1
        waiting = new
        back = []
        files += new
        self.closed = closed
        let mine = turn
        timer = Task { [weak self] in
            try? await Task.sleep(for: .seconds(seconds))
            if !Task.isCancelled { self?.finish(mine) }
        }
        return mine
    }

    /// Nothing has happened to them yet. False: too late.
    func undo(_ turn: Int) -> Bool {
        guard turn == self.turn, !waiting.isEmpty else { return false }
        timer?.cancel()
        forget(waiting)
        back = waiting
        waiting = []
        return true
    }

    /// Now for good. `only`: when it is still about those.
    @discardableResult
    func finish(_ only: Int? = nil) -> Task<Void, Never>? {
        guard !waiting.isEmpty, only == nil || only == turn else { return nil }
        timer?.cancel()
        let going = waiting
        waiting = []
        closed()
        let task = Task {
            await delete(going)
            forget(going)
            rounds += 1
            await done()
        }
        last = task
        return task
    }

    /// Before something new is downloaded: nothing waits and nothing is being deleted when this
    /// returns. The same link would find the old file, and lose it a moment later.
    func settle() async {
        finish()
        await last?.value
    }

    private func forget(_ some: [LibraryFile]) {
        let paths = Set(some.map(\.path))
        files.removeAll { paths.contains($0.path) }
    }

    // ----- for the lists

    func has(_ path: String) -> Bool { files.contains { $0.path == path } }
    func has(_ item: Item) -> Bool { files.contains { $0.itemId == item.id || $0.path == item.path } }

    func without(_ list: [LibraryFile]) -> [LibraryFile] {
        if files.isEmpty { return list }
        let gone = Set(files.map(\.path))
        return list.filter { !gone.contains($0.path) }
    }

    func without(_ items: [Item]) -> [Item] { files.isEmpty ? items : items.filter { !has($0) } }
}

extension PrismStore {
    /// The downloads the lists show: without those whose file was just deleted.
    var listed: [Item] { FileBin.shared.without(items) }
}

extension Storage {
    /// As if these files were gone already.
    nonisolated func without(_ files: [LibraryFile]) -> Storage {
        var s = self
        for f in files {
            let size = min(f.size, s.usedByPrism)
            s.usedByPrism -= size
            s.free += size
            guard let n = s.categories.firstIndex(where: { $0.category == f.category }) else { continue }
            s.categories[n].bytes -= min(f.size, s.categories[n].bytes)
            s.categories[n].files -= min(1, s.categories[n].files)
        }
        s.categories.removeAll { $0.files == 0 }
        return s
    }
}
