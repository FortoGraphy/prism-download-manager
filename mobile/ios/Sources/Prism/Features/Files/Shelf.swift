import Foundation
import PrismCore
import PrismShared
import SwiftUI

/// What the Files screen shows of all the files, and in what order. Pure, so it can be tested.
nonisolated struct FilesLens: Codable, Equatable, Sendable {
    enum Sort: String, Codable, CaseIterable, Sendable {
        case newest, name, largest

        var title: String {
            switch self {
            case .newest: t("Newest")
            case .name: t("By name")
            case .largest: t("Largest")
            }
        }
    }

    var category: String?
    /// One kind of files, by its colour ("type-video"). Belongs to a page, so it isn't kept.
    var kind: String?
    var sort = Sort.newest
    var search = ""

    private enum CodingKeys: String, CodingKey { case sort }

    func shown(_ files: [LibraryFile]) -> [LibraryFile] {
        let words = Self.plain(search).split(separator: " ")
        let found = files.filter { f in
            guard category == nil || f.category == category, kind == nil || f.group == kind else { return false }
            guard !words.isEmpty else { return true }
            let text = Self.plain(f.name + "\n" + (f.title ?? "") + "\n" + f.folder)
            return words.allSatisfy { text.contains($0) }
        }
        return switch sort {
        case .newest: found.sorted { ($0.changedAt, $1.path) > ($1.changedAt, $0.path) }
        case .largest: found.sorted { ($0.size, $1.path) > ($1.size, $0.path) }
        case .name: found.sorted { $0.shown.localizedStandardCompare($1.shown) == .orderedAscending }
        }
    }

    /// What a page shows, and the first ones of everything (some more: a few may wait to be deleted).
    func pages(_ files: [LibraryFile]) -> (page: [LibraryFile], top: [LibraryFile]) {
        let page = shown(files)
        if category == nil, kind == nil, search.isEmpty { return (page, Array(page.prefix(60))) }
        return (page, Array(FilesLens(sort: sort).shown(files).prefix(60)))
    }

    /// Without accents and capitals: "Přílet" is found by "prilet".
    static func plain(_ s: String) -> String { s.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: nil) }
}

/// The files Prism has in the phone. One for the whole app: the player and the picture viewer go
/// on through the same list the user came from.
@Observable
final class Shelf {
    static let shared = Shelf()

    /// nil = not read yet.
    private(set) var files: [LibraryFile]?
    private(set) var storage: Storage?
    private(set) var problem: Problem?
    private(set) var lens = FilesLens()
    /// What the lens lets through, sorted away from the main thread.
    private(set) var shown: [LibraryFile] = []
    /// The first ones in the same order, whatever a page of one kind narrows.
    private(set) var top: [LibraryFile] = []
    static let most = 12
    var grid = UserDefaults.standard.object(forKey: "files.grid") as? Bool ?? true { didSet { UserDefaults.standard.set(grid, forKey: "files.grid") } }

    private(set) var picking = false
    private(set) var picked: Set<String> = []

    /// The folder a file was opened from, and the one that was opened first: coming back, the arrow
    /// still knows the way up.
    @ObservationIgnored var inside: (root: String, at: String)?
    /// Files of a folder that is open over the library.
    @ObservationIgnored var around: [LibraryFile] = []
    @ObservationIgnored private var reading: Task<Void, Never>?
    @ObservationIgnored private var again = false
    /// How what is read next comes to the screen.
    @ObservationIgnored private var glide: Animation?
    @ObservationIgnored private var sorting = 0

    init() {
        if let data = UserDefaults.standard.object(forKey: "files.lens") as? Data, let l = try? JSONDecoder().decode(FilesLens.self, from: data) { lens = l }
    }

    func file(_ path: String) -> LibraryFile? { files?.first { $0.path == path } ?? around.first { $0.path == path } }

    var chosen: [LibraryFile] { shown.filter { picked.contains($0.path) } }

    /// Categories that have something, the fullest first.
    var categories: [String] {
        var count: [String: Int] = [:]
        for f in files ?? [] { count[f.category, default: 0] += 1 }
        return count.sorted { ($0.value, $1.key) > ($1.value, $0.key) }.map(\.key)
    }

    /// The kinds that are here, with how many of each, in the order of the tiles.
    var kinds: [(id: String, count: Int)] {
        var count: [String: Int] = [:]
        for f in files ?? [] { count[f.group, default: 0] += 1 }
        return ItemKinds.all.compactMap { k in count[k].map { (k, $0) } }
    }

    /// How many folders they lie in.
    var folders: Int { Set((files ?? []).map(\.folder)).count }

    // ----- reading

    /// Reads everything again; more calls at once are one more reading at the end. `glide`: something new
    /// came to those that are seen; they make room for it.
    func read(_ store: PrismStore, glide: Animation? = nil) async {
        if let glide { self.glide = glide }
        if let reading {
            again = true
            return await reading.value
        }
        let task = Task { [weak self] in
            repeat {
                self?.again = false
                await self?.readOnce(store)
            } while self?.again == true
        }
        reading = task
        await task.value
        reading = nil
    }

    private func readOnce(_ store: PrismStore) async {
        guard let core = store.core else {
            problem = Problem(tk("Prism is still starting."), fix: .retry)
            return
        }
        do {
            async let space = try? core.storage()
            let list = try await core.library()
            let lens = lens
            let (seen, first) = await Task.detached(priority: .userInitiated) { lens.pages(list) }.value
            // Not what was deleted, also meanwhile, and can still come back.
            let bin = FileBin.shared
            if files != nil, self.glide != nil { await Finger.up() }
            let glide = files == nil ? nil : self.glide
            self.glide = nil
            let (all, some) = (bin.without(list), bin.without(seen))
            let same = lens == self.lens
            withAnimation(glide) {
                if files != all { files = all }
                // The lens may have changed meanwhile.
                if same {
                    let first = Array(bin.without(first).prefix(Self.most))
                    if glide != nil, shown != some || top != first { Home.shared.moved() }
                    if shown != some { shown = some }
                    if top != first { top = first }
                }
            }
            problem = nil
            if !same { sort() }
            picked.formIntersection(all.map(\.path))
            if let s = await space { storage = s.without(bin.files) }
        } catch {
            if files == nil { problem = Problem(error) }
        }
    }

    func look(_ change: (inout FilesLens) -> Void) {
        var new = lens
        change(&new)
        guard new != lens else { return }
        lens = new
        if let data = try? JSONEncoder().encode(new) { UserDefaults.standard.set(data, forKey: "files.lens") }
        sort()
    }

    private func sort() {
        guard let files else { return }
        sorting += 1
        let (turn, lens) = (sorting, lens)
        Task {
            let (seen, first) = await Task.detached(priority: .userInitiated) { lens.pages(files) }.value
            guard turn == sorting else { return }
            shown = FileBin.shared.without(seen)
            top = Array(FileBin.shared.without(first).prefix(Self.most))
        }
    }

    /// Deleted ones, at once.
    func forget(_ some: [LibraryFile]) {
        let paths = Set(some.map(\.path))
        storage = storage?.without(some)
        files?.removeAll { paths.contains($0.path) }
        shown.removeAll { paths.contains($0.path) }
        top.removeAll { paths.contains($0.path) }
        around.removeAll { paths.contains($0.path) }
        picked.subtract(paths)
        if picking, picked.isEmpty { stop() }
    }

    // ----- picking

    func pick(_ path: String?) {
        picking = true
        if let path { picked.insert(path) }
    }

    func toggle(_ path: String) { if picked.remove(path) == nil { picked.insert(path) } }
    func pick(all on: Bool) { picked = on ? Set(shown.map(\.path)) : [] }

    func stop() {
        picking = false
        picked = []
    }

    // ----- for the player and the pictures

    /// The files of one kind around this one, in the order they are shown; at most a thousand.
    func near(_ path: String, kind: FileKind) -> [LibraryFile] {
        for list in [shown, around, files ?? []] {
            let same = list.filter { $0.kind == kind }
            guard let at = same.firstIndex(where: { $0.path == path }) else { continue }
            let from = max(0, min(at - 300, same.count - 1000))
            return Array(same[from..<min(same.count, from + 1000)])
        }
        return file(path).map { [$0] } ?? []
    }
}

extension LibraryFile {
    /// The tile it is under.
    nonisolated var group: String { ItemKinds.known.contains(tint) ? tint : "type-other" }

    /// The file of a finished download, or the folder of a torrent.
    nonisolated init?(of item: Item) {
        guard item.status == .completed, !item.trashed else { return nil }
        self.init(at: item.path)
        itemId = item.id
        title = item.title
        if let s = item.size { size = s }
    }

    /// A file the core didn't tell about: inside a folder of a torrent, or just converted.
    nonisolated init?(at path: String) {
        let url = URL(fileURLWithPath: path)
        guard let v = try? url.resourceValues(forKeys: [.fileSizeKey, .contentModificationDateKey, .isDirectoryKey]) else { return nil }
        let folder = v.isDirectory == true
        let look = folder ? ("folder", "type-other") : FileKind.look(url.lastPathComponent)
        self.init(
            path: path, name: url.lastPathComponent, folder: "", size: UInt64(v.fileSize ?? 0), changedAt: Int64((v.contentModificationDate ?? .distantPast).timeIntervalSince1970 * 1000),
            category: "", itemId: nil, isFolder: folder, title: nil, thumbnail: nil, duration: nil, icon: look.0, tint: look.1
        )
    }
}
