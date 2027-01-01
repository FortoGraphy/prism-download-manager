import PrismCore
import PrismShared
import SwiftUI

/// What is inside a folder: a torrent of more files, an extracted archive.
struct FolderScreen: View {
    /// The folder it was opened with; the way back doesn't lead above it.
    let path: String
    @State private var at: String
    @State private var again = 0
    @State private var job: FileJob?
    @Environment(Navigation.self) private var nav

    init(path: String) {
        let back = Shelf.shared.inside.flatMap { $0.at == path ? $0.root : nil }
        self.path = back ?? path
        _at = State(initialValue: path)
    }

    var body: some View {
        ZStack {
            Backdrop().underBars()
            Screen {
                ScreenHeader(FolderList.name(at), back: { nav.leave() }, small: true) { EmptyView() }
            } content: {
                Loading(id: "\(at) \(again) \(FileBin.shared.rounds)") { try await Self.read(at) } content: { all in
                    let files = FileBin.shared.without(all)
                    if files.isEmpty {
                        EmptyState(t("The folder is empty."))
                    } else {
                        FolderList(files: files, act: { job = $0 }) { f in
                            if f.isFolder { at = f.path } else {
                                Shelf.shared.around = files
                                Shelf.shared.inside = (path, at)
                                nav.under = at
                                nav.cover = .player(f.path)
                            }
                        }
                        .id(at)
                    }
                }
            }
        }
        .fileJobs($job, leave: {
            nav.inner = nil
            nav.leave()
        }) { _ in again += 1 }
        // The arrow and the finger from the edge do the same.
        .onAppear { nav.inner = up }
    }

    /// One folder up. False in the first one: then the page itself is left.
    private func up() -> Bool {
        guard at != path else {
            Shelf.shared.inside = nil
            return false
        }
        at = (at as NSString).deletingLastPathComponent
        return true
    }

    nonisolated static func read(_ path: String) async throws -> [LibraryFile] {
        try await Task.detached(priority: .userInitiated) {
            guard let names = try? FileManager.default.contentsOfDirectory(atPath: path) else { throw Problem(tk("The folder isn't there any more.")) }
            let files = names.filter { !coming($0) }.compactMap { LibraryFile(at: path + "/" + $0) }
            return files.sorted { a, b in a.isFolder != b.isFolder ? a.isFolder : a.name.localizedStandardCompare(b.name) == .orderedAscending }
        }.value
    }
}

/// Not a file yet, or not one for people, as the core and Android know them: a folder doesn't show it.
nonisolated func coming(_ name: String) -> Bool {
    let n = name.lowercased()
    return n.hasPrefix(".") || n.contains(".prismtmp.")
        || [".prism", ".part", ".ytdl", ".prismpart", ".prismpart.d", ".tmp", ".prism-part", ".prismmeta.txt"].contains { n.hasSuffix($0) }
}
