import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The video whose quality is being picked again, by the address of its page. It waits meanwhile:
/// with a yes the core puts the new one in its place (`VideoForm.replaces`), closing the question lets
/// it go on.
final class NewQuality {
    static let shared = NewQuality()
    private var waiting: (page: String, id: String, runs: Bool)?

    /// `runs`: it was running, and does again when nothing else is picked. One that has failed stays so.
    func wait(_ page: String, _ id: String, runs: Bool = true) { waiting = (page, id, runs) }

    /// The one that waits for an answer about this page.
    func waits(_ page: String) -> String? { waiting.flatMap { $0.page == page ? $0.id : nil } }

    /// The question is over: the one that goes on now, once.
    func take(_ page: String) -> String? {
        guard let it = waiting, it.page == page else { return nil }
        waiting = nil
        return it.runs ? it.id : nil
    }
}

extension Actions {
    /// Those of them that "Cancel" may take away: a file that is finished meanwhile stays.
    nonisolated static func coming(_ items: [Item]) -> [Item] { items.filter { $0.status != .completed && !$0.trashed } }

    /// Takes back what was only just added: nothing of it stays, but a finished file does.
    func cancel(_ items: [Item]) async {
        let ids = Self.coming(items.compactMap { store.item($0.id) }).map(\.id)
        guard !ids.isEmpty else { return }
        await ours(ids, drop: true) {
            // What the system had may have been its last part: then it is finished now.
            let left = Self.coming(ids.compactMap { store.item($0) }).map(\.id)
            guard !left.isEmpty else { return }
            await attempt { _ = try await core().deleteItems(ids: left, deleteFiles: true, permanent: true) }
        }
    }

    /// Asks for the quality again; the download waits for the answer.
    func changeQuality(_ item: Item, nav: Navigation) async {
        // The core knows which video of the page it was.
        let page = if case .video(let p)? = try? await store.run({ $0.askAgain(id: item.id) }) { p } else { item.pageURL }
        let runs = item.status.canPause
        if runs { await pause([item.id]) }
        NewQuality.shared.wait(page, item.id, runs: runs)
        nav.ask(.video(pageUrl: page))
    }
}
