import PrismCore
import PrismShared
import SwiftUI

/// Everything that can be done with files, in the order of the menu.
enum FileAct: CaseIterable {
    case share, send, photos, convert, shrink, zip, extract, rename, move, download, delete

    var title: String {
        switch self {
        case .share: t("Share")
        case .send: t("Send with Prism Send…")
        case .photos: t("Save in Photos")
        case .convert: t("Convert to…")
        case .shrink: t("Make smaller")
        case .zip: t("Pack into ZIP")
        case .extract: t("Extract here")
        case .rename: t("Rename")
        case .move: t("Move to folder")
        case .download: t("Show the download")
        case .delete: t("Delete")
        }
    }

    var icon: String {
        switch self {
        case .share: "share-up"
        case .send: "send"
        case .photos: "images"
        case .convert: "convert"
        case .shrink: "shrink"
        case .zip: "compressed"
        case .extract: "file-archive"
        case .rename: "rename"
        case .move: "folder"
        case .download: "download"
        case .delete: "trash"
        }
    }

    /// What people look for most; the others are under "More". Six lines are enough to choose from.
    static func first(_ acts: [FileAct]) -> [FileAct] {
        if acts.count <= 6 { return acts }
        let third: FileAct = acts.contains(.photos) ? .photos : acts.contains(.extract) ? .extract : .move
        let main: Set<FileAct> = [.share, .send, third, acts.contains(.rename) ? .rename : .move, .delete]
        return acts.filter(main.contains)
    }

    /// Which make sense for these files. What doesn't isn't shown at all.
    nonisolated static func of(_ files: [LibraryFile], extractable: Bool) -> [FileAct] {
        guard !files.isEmpty else { return [] }
        let one = files.count == 1
        let kinds = Set(files.map(\.kind))
        let media = kinds.allSatisfy(\.isMedia)
        return allCases.filter { a in
            switch a {
            case .share, .move, .delete: true
            // An archive in an archive helps nobody.
            case .zip: !(one && extractable)
            case .send: true
            case .photos: files.allSatisfy { PhotoSaver.takes($0) }
            // One format for all of them, so only of one kind.
            case .convert: media && kinds.count == 1
            case .shrink: media && one
            case .extract: one && extractable
            case .rename: one
            case .download: one && files[0].itemId != nil
            }
        }
    }
}

extension PhotoSaver {
    nonisolated static func takes(_ f: LibraryFile) -> Bool {
        (f.kind == .picture || f.kind == .video) && !f.isFolder
            && ["jpg", "jpeg", "png", "heic", "heif", "gif", "webp", "tif", "tiff", "mp4", "mov", "m4v"].contains((f.name as NSString).pathExtension.lowercased())
    }
}

/// A sheet about files. Whoever shows files has `@State var job: FileJob?` and `.fileJobs($job)`.
struct FileJob: Identifiable, Equatable {
    enum Kind: Hashable { case menu, rename, move, convert, shrink, password }
    var kind: Kind
    var files: [LibraryFile]
    /// Always the same: what was picked in the menu takes its place in the same sheet. A second sheet
    /// in place of the first one didn't close when its work was done.
    var id: Int { 0 }

    init(_ kind: Kind, _ files: [LibraryFile]) {
        self.kind = kind
        self.files = files
    }
}

extension View {
    /// `leave` closes what covers the app before another part of it is shown; `gone` hears of files
    /// that aren't there any more, with their new paths when they have some; `tells` says that a longer
    /// work has begun, where no row shows it.
    func fileJobs(_ job: Binding<FileJob?>, tells: Bool = false, leave: @escaping () -> Void = {}, gone: @escaping ([String: String?]) -> Void = { _ in }) -> some View {
        modifier(FileJobs(job: job, tells: tells, leave: leave, gone: gone))
    }
}

private struct FileJobs: ViewModifier {
    @Binding var job: FileJob?
    let tells: Bool
    let leave: () -> Void
    let gone: ([String: String?]) -> Void

    func body(content: Content) -> some View {
        content.sheet(item: $job) { j in
            FileJobPanel(job: j, tells: tells, next: { job = $0 }, leave: leave, gone: gone)
                .transformEnvironment(\.room) { $0.bar = 0 }
                .environment(\.column, nil)
        }
    }
}

private struct FileJobPanel: View {
    let job: FileJob
    let tells: Bool
    let next: (FileJob?) -> Void
    let leave: () -> Void
    let gone: ([String: String?]) -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    var body: some View {
        let first = job.files.first
        switch job.kind {
        case .menu: FileSheet(files: job.files, next: next, leave: leave, gone: gone)
        case .rename:
            if let first {
                let end = first.isFolder ? "" : (first.name as NSString).pathExtension
                WritePanel(t("Rename"), label: t("File name"), text: end.isEmpty ? first.name : (first.name as NSString).deletingPathExtension, icon: "rename", picks: .all) { name in
                    let result = await actions.rename(first, to: end.isEmpty ? name : name + "." + end)
                    if let new = result.path {
                        // Said here too: the page under this sheet has changed with the file.
                        next(nil)
                        gone([first.path: new])
                    }
                    return result.problem
                }
            }
        case .move:
            let dirs = Set(job.files.map { ($0.path as NSString).deletingLastPathComponent })
            FolderPanel(title: t("Move to folder"), now: dirs.count == 1 ? dirs.first : nil, button: t("Move here"), elsewhere: true) { dir in
                let moved = await actions.move(job.files, into: dir)
                next(nil)
                gone(moved.mapValues { $0 })
                Shelf.shared.stop()
                return true
            }
        case .convert: ConvertPanel(paths: job.files.map(\.path), tells: tells) { Shelf.shared.stop() }
        case .shrink: if let first { ShrinkPanel(path: first.path, tells: tells) { Shelf.shared.stop() } }
        case .password: if let first { FilePasswordPanel(file: first) }
        }
    }
}

/// An archive that isn't among the downloads wants its password.
private struct FilePasswordPanel: View {
    let file: LibraryFile
    @State private var remember = true
    @Environment(Actions.self) private var actions

    var body: some View {
        WritePanel(t("Archive password"), label: t("Password"), text: "", icon: "lock", button: t("Extract"), secret: true) {
            Toggle(isOn: $remember) { Text(t("Remember it for the next archives")).type(.body) }.toggleStyle(.prism)
        } save: { password in await actions.extract(path: file.path, password: password, remember: remember) }
    }
}

nonisolated extension Dictionary where Key == String, Value == String? {
    /// Files that are gone: they have no new path. A list can have the same one twice.
    static func gone(_ paths: [String]) -> Self { Dictionary(paths.map { ($0, nil) }) { first, _ in first } }
}

// ----- doing it

extension Actions {
    /// They go from every list now, and for good when Undo isn't offered any more. `also`: downloads that
    /// went into the trash with them and come back with them.
    func delete(files: [LibraryFile], also: [String] = []) {
        guard !files.isEmpty else { return }
        let (bin, nav) = (FileBin.shared, AppModel.shared.nav)
        // What is deleted doesn't play on, and its detail doesn't stay beside the list.
        Player.shared.files(gone: Set(files.map(\.path)))
        if let id = nav.picked, files.contains(where: { $0.itemId == id }) { nav.picked = nil }
        Shelf.shared.forget(files)
        Shelf.shared.stop()
        var offer: UUID?
        // A little longer than the offer, so a tap in its last moment still counts.
        let turn = bin.put(files, for: Notices.time(FileBin.seconds) + 0.4) { [notices] in if let offer { notices.close(offer) } }
        let size = files.reduce(0) { $0 + $1.size }
        let said = files.count + also.count == 1 ? t("Deleted: {name}", ["name": files[0].shown]) : t("{count} files deleted", ["count": files.count + also.count])
        offer = notices.undo(Format.line(said, size > 0 ? Format.bytes(size) : nil), seconds: FileBin.seconds, refused: { bin.finish(turn) }) { [store, weak self] in
            if !also.isEmpty { await self?.restore(also) }
            if bin.undo(turn) { await Shelf.shared.read(store) }
        }
    }

    /// The end of it (`FileBin.delete`). That it worked was said already.
    func deleteForGood(_ files: [LibraryFile]) async {
        do {
            let gone = Int(try await core().deleteFiles(paths: files.map(\.path)))
            guard gone < files.count else { return }
            notices.say(t("{done} of {count} files deleted. The rest can't be deleted.", ["done": gone, "count": files.count]), icon: "warning", tone: .warning)
        } catch {
            notices.fail(error)
        }
    }

    func rename(_ file: LibraryFile, to name: String) async -> (path: String?, problem: Problem?) {
        do {
            let new = try await core().renameFile(path: file.path, name: name)
            if new != file.path { renamed([file.path: new]) }
            await Shelf.shared.read(store)
            return (new, nil)
        } catch {
            return (nil, Problem(error))
        }
    }

    /// What plays from them goes on, and so does its page.
    func renamed(_ paths: [String: String]) {
        Player.shared.files(gone: [], renamed: paths)
        AppModel.shared.nav.files(renamed: paths)
    }

    /// Their new paths. A taken name gets a number; nothing is ever replaced.
    func move(_ files: [LibraryFile], into dir: String) async -> [String: String] {
        let ids = files.compactMap(\.itemId)
        var done: [String: String] = [:]
        var moved = 0
        if !ids.isEmpty {
            await ours(ids) { await attempt { moved = Int(try await core().moveItems(ids: ids, dir: dir).first ?? 0) } }
            for f in files { if let id = f.itemId, let item = store.item(id), item.path != f.path { done[f.path] = item.path } }
        }
        // Converted, extracted and received files aren't in the list of downloads.
        let loose = files.filter { $0.itemId == nil }.map(\.path)
        if !loose.isEmpty {
            await attempt {
                let there = try await core().moveFiles(paths: loose, dir: dir).moved
                for f in there { done[f.from] = f.to }
                moved += there.count
            }
        }
        renamed(done)
        await Shelf.shared.read(store)
        if moved == files.count {
            notices.say(t("Moved to {folder}", ["folder": FolderTree.downloads.title(dir)]), icon: "folder")
        } else {
            notices.say(t("{done} of {count} files moved. The rest stayed where it was.", ["done": moved, "count": files.count]), icon: "info", tone: .warning)
        }
        return done
    }

    /// Takes an archive out into a folder beside it; what stops it comes back (a password, no room).
    /// By its path also when it is a download: the core knows whose file it is and notes it there, and
    /// only this call says how it ended.
    func extract(path: String, password: String? = nil, remember: Bool = false) async -> Problem? {
        do {
            let folder = try await core().extractArchiveFile(path: path, password: password, remember: remember)
            await Shelf.shared.read(store)
            notices.say(t("Extracted to {folder}", ["folder": (folder as NSString).lastPathComponent]), icon: "file-archive")
            return nil
        } catch { return Problem(error) }
    }

    func zip(_ files: [LibraryFile]) async {
        let paths = files.map(\.path)
        if await attempt({ try await store.run { _ = try $0.zip(paths: paths) } }) { Shelf.shared.stop() }
    }

    func savePhotos(_ files: [LibraryFile]) async {
        var saved = 0
        for f in files {
            guard await attempt({ try await PhotoSaver.save(URL(fileURLWithPath: f.path), video: f.kind == .video) }) else { break }
            saved += 1
        }
        if saved == files.count {
            notices.say(t("Saved to Photos"), icon: "images")
            Shelf.shared.stop()
        }
    }

    func send(_ files: [LibraryFile], nav: Navigation) {
        let urls = files.map { URL(fileURLWithPath: $0.path) }
        nav.given += urls.filter { !nav.given.contains($0) }
        nav.uncover()
        Shelf.shared.stop()
        nav.go(.send)
    }
}
