import PrismCore
import PrismShared
import SwiftUI

/// Everything Prism has in the phone: the kinds of files as tiles, and what came last.
struct FilesScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room
    @Environment(\.calm) private var calm
    @Environment(\.isShown) private var visible
    @Environment(\.scenePhase) private var phase
    @State private var shelf = Shelf.shared
    @State private var job: FileJob?
    @State private var tops = 0

    private var alone: Bool { nav.paths[.files]?.isEmpty != false }

    var body: some View {
        ScrollViewReader { scroll in
            Screen(width: nil) {
                if shelf.picking, alone { PickedFilesHeader() } else { header }
            } content: {
                Color.clear.frame(height: 0).accessibilityHidden(true).id("files.top")
                content
                // The bar of the picked files is higher than the app's own.
                if shelf.picking { Color.clear.frame(height: 72).accessibilityHidden(true) }
            }
            .modifier(ToTop(turn: tops) { scroll.scrollTo("files.top", anchor: .top) })
            .onChange(of: nav.turns) {
                guard nav.tab == .files else { return }
                shelf.stop()
                tops += 1
            }
        }
        .filesBar($job, on: alone)
        .onChange(of: nav.tab) { shelf.stop() }
        // Files come and go in the system's Files app too.
        .task(id: visible && phase != .background) { if visible, phase != .background { await shelf.read(store) } }
        .task {
            for await event in store.events() {
                switch event {
                case .completed, .itemsRemoved, .reload: await shelf.read(store)
                case .mediaJob(let j) where !j.runs: await shelf.read(store, glide: Moves.change(calm))
                default: break
                }
            }
        }
        // Without this the name would replace those of everything inside.
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("files")
    }

    private var header: some View {
        ScreenHeader(t("Files")) {
            HStack(spacing: 8) {
                if shelf.files?.isEmpty == false {
                    IconButton("search", t("Search files")) { nav.push(.files("search")) }.accessibilityIdentifier("files.search")
                }
                if room.kind == .narrow { IconButton("settings", t("Settings")) { nav.go(.settings) }.accessibilityIdentifier("settings") }
            }
        }
    }

    @ViewBuilder private var content: some View {
        if let files = shelf.files {
            VStack(alignment: .leading, spacing: 0) {
                FileJobsRunning { _ in true }
                if files.isEmpty {
                    EmptyState(t("No files yet"), text: t("Finished downloads are here, and in the Files app under Prism."), button: (t("Add download"), "plus", { nav.sheet = .add(nav.draft) }))
                } else {
                    KindTiles()
                    HStack(spacing: 4) {
                        Text(shelf.lens.sort.title).type(.headline).accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 0)
                        FilesMenu()
                    }
                    .frame(minHeight: 44)
                    .padding(.top, 18)
                    .padding(.trailing, -10)
                    FileList(files: shelf.top) { job = $0 }
                    if files.count > shelf.top.count {
                        ActionButton(t("Show all files ({count})", ["count": files.count]), kind: .ghost, small: true) { nav.push(.files("all")) }
                            .frame(maxWidth: .infinity).padding(.top, 14).accessibilityIdentifier("files.all")
                    }
                    StorageRow(storage: shelf.storage) { nav.push(.screen("storage")) }.padding(.top, 22)
                }
            }
            .deafWhileMoving()
        } else if let problem = shelf.problem {
            ProblemState(problem: problem) { _ in await shelf.read(store) }
        } else {
            FilesSkeleton()
        }
    }
}

/// What kinds of files are here, and how many of each. A tap opens them.
struct KindTiles: View {
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        let kinds = Shelf.shared.kinds
        let count = letters.isAccessibilitySize ? 1 : room.kind == .narrow ? 2 : Self.columns(kinds.count + 1, room.size.width)
        let columns = Array(repeating: GridItem(.flexible(), spacing: 10), count: count)
        // The last one alone on its row takes all of it.
        let alone = count > 1 && kinds.count % count == 0
        VStack(spacing: 10) {
            LazyVGrid(columns: columns, spacing: 10) {
                ForEach(kinds, id: \.id) { k in tile(ItemKinds.icon(k.id), theme.type(k.id), ItemKinds.name(k.id), k.count) { nav.push(.files(k.id)) }.accessibilityIdentifier("files.\(k.id)") }
                if !alone { folders }
            }
            if alone { folders }
        }
        .padding(.top, 4)
    }

    private var folders: some View {
        tile("folder", theme.type("type-other"), t("Folders"), Shelf.shared.folders) { nav.push(.files("folders")) }.accessibilityIdentifier("files.folders")
    }

    /// As many as have room for their names, and rows about equally long.
    nonisolated static func columns(_ tiles: Int, _ width: CGFloat) -> Int {
        let fit = max(2, Int((width - 90) / 175))
        let rows = (tiles + fit - 1) / fit
        return max(1, (tiles + rows - 1) / max(1, rows))
    }

    private func tile(_ icon: String, _ color: Color, _ name: String, _ count: Int, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 11) {
                IconTile(icon, tint: color, side: 40)
                VStack(alignment: .leading, spacing: 1) {
                    Text(name).type(.label).fontWeight(.semibold).lineLimit(1).minimumScaleFactor(0.8)
                    Text("\(count)").type(.caption, digits: true).foregroundStyle(theme.text2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(10)
            .cardPlate(radius: 20)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.98))
        .accessibilityElement()
        .accessibilityLabel("\(name), \(count)")
        .accessibilityAddTraits(.isButton)
    }
}

/// Order, pictures or lines, and picking: one button for all of it. `categories`: also the user's own.
private struct FilesMenu: View {
    var categories = false
    @Environment(PrismStore.self) private var store

    var body: some View {
        let shelf = Shelf.shared
        Menu {
            ForEach(FilesLens.Sort.allCases, id: \.self) { s in MenuChoice(s.title, on: shelf.lens.sort == s) { shelf.look { $0.sort = s } } }
            Divider()
            MenuItem(shelf.grid ? t("Show as a list") : t("Show as pictures"), icon: shelf.grid ? "list" : "grid") { shelf.grid.toggle() }
            if categories, shelf.categories.count > 1 {
                Menu(t("Category")) {
                    MenuChoice(t("All"), on: shelf.lens.category == nil) { shelf.look { $0.category = nil } }
                    ForEach(shelf.categories, id: \.self) { id in
                        MenuChoice(store.category(id).map { displayName($0.name) } ?? t("Other"), on: shelf.lens.category == id) { shelf.look { $0.category = id } }
                    }
                }
            }
            Button(t("Select")) { shelf.pick(nil) }
        } label: {
            IconPlate(icon: "sort-desc", kind: categories ? .framed : .bare, dot: shelf.lens.category != nil)
        }
        .accessibilityLabel(t("Sort: {order}", ["order": shelf.lens.sort.title]))
        .accessibilityIdentifier("files.sort")
    }
}

/// Files as pictures or in lines of a card.
private struct FileList: View {
    let files: [LibraryFile]
    let act: (FileJob) -> Void
    @State private var reel = Reel()
    @Environment(\.room) private var room
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        let cut = reel.cut(files)
        VStack(spacing: 0) {
            all(cut)
            ReelEnd(reel: $reel, count: files.count)
        }
        .onChange(of: Shelf.shared.lens) { reel.rewind() }
    }

    @ViewBuilder private func all(_ files: ArraySlice<LibraryFile>) -> some View {
        if Shelf.shared.grid {
            LazyVGrid(columns: letters.isAccessibilitySize && room.kind == .narrow ? [GridItem(.flexible())] : [GridItem(.adaptive(minimum: room.kind == .narrow ? 148 : 190), spacing: 12)], spacing: 18) {
                ForEach(files) { f in FileCell(file: f, act: { act(FileJob($0, [f])) }) }
            }
            .padding(.top, 4)
        } else {
            LazyVStack(spacing: 0) {
                ForEach(files) { f in
                    FileRow(file: f, act: { act(FileJob($0, [f])) }, last: true)
                        .padding(.leading, 14).padding(.trailing, 14)
                        .surface(.card)
                        .modifier(CardRow(first: f.path == files.first?.path, last: f.path == self.files.last?.path, line: 78))
                }
            }
            .padding(.top, 4)
        }
    }
}

private struct PickedFilesHeader: View {
    var body: some View {
        let shelf = Shelf.shared
        HStack(spacing: 8) {
            IconButton("close", t("Cancel the selection")) { shelf.stop() }.accessibilityIdentifier("pick.stop")
            Text(t("{count} selected", ["count": shelf.picked.count])).type(.title2, digits: true).lineLimit(1).minimumScaleFactor(0.7).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            let all = shelf.picked.count >= shelf.shown.count
            ActionButton(all ? t("Select none") : t("Select all"), kind: .ghost, small: true) { shelf.pick(all: !all) }
        }
        .frame(minHeight: 44)
    }
}

private extension View {
    /// Files have just moved by themselves: a tap in this moment was meant for what stood there before
    /// (`Home.moved`).
    func deafWhileMoving() -> some View { overlay { TapSink().allowsHitTesting(Home.shared.moving) } }

    /// What can be done with the picked files, over the bar of the app. `on`: this page is on top.
    func filesBar(_ job: Binding<FileJob?>, on: Bool) -> some View { modifier(FilesBar(job: job, on: on)) }
}

private struct FilesBar: ViewModifier {
    @Binding var job: FileJob?
    let on: Bool
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room
    @Environment(\.calm) private var calm

    func body(content: Content) -> some View {
        let picks = Shelf.shared.picking && on
        content
            .overlay(alignment: .bottom) {
                if picks { PickedFiles(files: Shelf.shared.chosen, job: $job).padding(.bottom, OverBar.place(room, nav) + 14).transition(Moves.from(.bottom, calm)) }
            }
            .animation(Moves.change(calm), value: picks)
            .fileJobs($job)
    }
}

/// "Prism takes 393 MB · 7,6 GB free", at the end: what it leads to.
private struct StorageRow: View {
    let storage: Storage?
    let open: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        if let s = storage {
            let words = t("Prism takes {size} · {free} free", ["size": Format.bytes(s.usedByPrism), "free": Format.bytes(s.free)])
            Button(action: open) {
                HStack(spacing: 12) {
                    Icon("hard-drive", size: 20).foregroundStyle(theme.text2)
                    Text(words).type(.label, digits: true).frame(maxWidth: .infinity, alignment: .leading).multilineTextAlignment(.leading)
                    Chevron()
                }
                .padding(.horizontal, 16)
                .frame(minHeight: 54)
                .cardPlate(radius: 20)
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityElement()
            .accessibilityLabel(t("Storage") + ": " + words)
            .accessibilityAddTraits(.isButton)
            .accessibilityIdentifier("files.storage")
        }
    }
}

/// The files of one kind, under its tile; "all" and "search": every one; "folders": as they lie in
/// the phone.
struct FilesOfKind: View {
    let id: String
    @State private var job: FileJob?
    @FocusState private var typing: Bool
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav

    private var kind: String? { ItemKinds.known.contains(id) ? id : nil }
    /// "category:ID", from Storage.
    private var category: String? { id.hasPrefix("category:") ? String(id.dropFirst(9)) : nil }
    private var title: String {
        if let category { return store.category(category).map { displayName($0.name) } ?? t("Other") }
        return kind.map { ItemKinds.name($0) } ?? t("All files")
    }

    var body: some View {
        if id == "folders" {
            FoldersOfFiles()
        } else {
            let shelf = Shelf.shared
            Screen(width: nil) {
                if shelf.picking { PickedFilesHeader() } else { PageHeader(title) { FilesMenu(categories: true) } }
            } content: {
                VStack(alignment: .leading, spacing: 0) {
                    SearchField(t("Search files"), text: Binding { shelf.lens.search } set: { new in shelf.look { $0.search = new } }, focus: $typing)
                        .padding(.bottom, 14)
                    FileJobsRunning(here: has)
                    if shelf.files == nil {
                        if let problem = shelf.problem { ProblemState(problem: problem) { _ in await shelf.read(store) } } else { FilesSkeleton() }
                    } else if shelf.shown.isEmpty, shelf.lens.kind == kind {
                        EmptyState(t("No file matches."), button: shelf.lens.search.isEmpty && shelf.lens.category == nil ? nil : (t("Show all"), nil, { shelf.look { ($0.search, $0.category) = ("", nil) } }))
                    } else {
                        FileList(files: shelf.shown) { job = $0 }
                    }
                    if shelf.picking { Color.clear.frame(height: 72).accessibilityHidden(true) }
                }
                .deafWhileMoving()
            }
            .filesBar($job, on: true)
            // The app was started again right on this page: nobody has read them yet.
            .task(id: store.phase) { if store.phase == .ready, shelf.files == nil { await shelf.read(store) } }
            .onAppear {
                shelf.look { ($0.kind, $0.category) = (kind, category) }
                if id == "search" { typing = true }
            }
            .onDisappear {
                // A file or a picture may have covered it: then it stays as it is.
                guard nav.paths[.files]?.last != .files(id) else { return }
                shelf.stop()
                shelf.look { ($0.kind, $0.category, $0.search) = (nil, nil, "") }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("files.page")
        }
    }

    /// The work is with a file that is on this page.
    private func has(_ job: MediaJob) -> Bool {
        let shelf = Shelf.shared
        if kind == nil, category == nil, shelf.lens.category == nil, shelf.lens.search.isEmpty { return true }
        let paths = Set(job.inputs)
        // The list is a moment behind when the page opens: its first files can still be of another kind.
        return shelf.shown.contains { paths.contains($0.path) && (kind == nil || $0.group == kind) }
    }
}

/// The folders of Prism, as the system's Files app shows them.
private struct FoldersOfFiles: View {
    @State private var job: FileJob?
    @State private var again = 0
    @Environment(Navigation.self) private var nav

    var body: some View {
        Screen(width: nil) {
            PageHeader(t("Folders"))
        } content: {
            Loading(id: "\(again) \(FileBin.shared.rounds)") { try await FolderScreen.read(Folders.downloads.path) } content: { all in
                let files = FileBin.shared.without(all)
                if files.isEmpty {
                    EmptyState(t("The folder is empty."))
                } else {
                    FolderList(files: files, act: { job = $0 }) { nav.cover = .player($0.path) }
                }
            }
        }
        .fileJobs($job, gone: { _ in again += 1 })
    }
}

/// What lies in a folder, in lines of a card.
struct FolderList: View {
    let files: [LibraryFile]
    let act: (FileJob) -> Void
    let open: (LibraryFile) -> Void
    @State private var reel = Reel()

    var body: some View {
        VStack(spacing: 0) {
            // Of a folder inside of this one too.
            let at = files.first.map { ($0.path as NSString).deletingLastPathComponent + "/" }
            FileJobsRunning { j in at.map { at in j.inputs.contains { $0.hasPrefix(at) } } ?? false }
            LazyVStack(spacing: 0) {
                ForEach(reel.cut(files)) { f in
                    FileRow(file: f, act: { act(FileJob($0, [f])) }, open: { open(f) }, last: true)
                        .padding(.horizontal, 14)
                        .surface(.card)
                        .modifier(CardRow(first: f.path == files.first?.path, last: f.path == files.last?.path, line: 78))
                }
            }
            ReelEnd(reel: $reel, count: files.count)
        }
        .deafWhileMoving()
    }

    /// How a folder is called on the screen: those Prism has made by itself by the names of the kinds.
    /// On the disk they keep the English ones.
    nonisolated static func name(_ path: String) -> String {
        let name = (path as NSString).lastPathComponent
        return (path as NSString).deletingLastPathComponent == Folders.downloads.path ? displayName(name) : name
    }
}

/// The work with files that runs now: converting, making smaller, packing. The card comes and goes calmly,
/// with everything under it, and never under a finger or while it can't be seen.
private struct FileJobsRunning: View {
    /// Which of it belongs to the page it stands on.
    let here: (MediaJob) -> Bool
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    /// What the card shows; nil: the page has just opened.
    @State private var kept: [MediaJob]?
    /// The place of the card isn't over the upper edge of the page.
    @State private var seen = true

    var body: some View {
        let all = store.mediaJobs
        let now = all.filter { ($0.runs || $0.state == .failed) && here($0) }
        // One that is over stays as it ended until the card can go.
        let jobs = kept?.map { k in all.first { $0.id == k.id } ?? k } ?? now
        VStack(spacing: 0) {
            Color.clear.frame(height: 0)
            if !jobs.isEmpty {
                Card(padding: 0) {
                    VStack(spacing: 0) {
                        ForEach(jobs, id: \.id) { j in
                            VStack(spacing: 0) {
                                if j.id != jobs.first?.id { Hairline().padding(.leading, 16) }
                                row(j)
                            }
                        }
                    }
                }
                .padding(.bottom, 16)
                .transition(.opacity)
            }
        }
        .onGeometryChange(for: Bool.self) { $0.frame(in: .global).maxY > 30 } action: { seen = $0 }
        .task(id: Turn(ids: now.map(\.id), seen: seen)) { await follow(now) }
    }

    private struct Turn: Equatable {
        var ids: [String]
        var seen: Bool
    }

    private func follow(_ now: [MediaJob]) async {
        guard let old = kept else { return kept = now }
        guard seen, old.map(\.id) != now.map(\.id) else { return }
        // The new file comes to the list in the same moment as the card goes.
        if old.contains(where: { o in store.mediaJobs.contains { $0.id == o.id && $0.state == .done } }) {
            await Shelf.shared.read(store, glide: Moves.change(calm))
        }
        await Finger.up()
        guard !Task.isCancelled else { return }
        Home.shared.moved()
        withAnimation(Moves.change(calm)) { kept = now }
    }

    private func row(_ j: MediaJob) -> some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 6) {
                Text(title(j)).type(.label).lineLimit(2).truncationMode(.middle)
                if j.state == .failed {
                    Text(j.problem.map { t($0) } ?? t("Something went wrong")).type(.caption).foregroundStyle(theme.danger)
                } else {
                    ProgressBeam(fraction: j.state == .done ? 1 : j.state == .cancelled ? 0 : j.state == .running ? j.progress : nil)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            MediaJobCross(job: j)
        }
        .padding(.leading, 16).padding(.trailing, 6).padding(.vertical, 10)
    }

    private func title(_ j: MediaJob) -> String {
        // Its reason stands under the name.
        if j.state == .failed { return j.name }
        let what = switch j.op {
        case "shrink": t("Making smaller")
        case "zip": t("Packing into ZIP")
        case "gif": t("Making a GIF")
        default: t("Converting")
        }
        return Format.line(what, j.name)
    }
}

/// A file with its picture, for the grid.
private struct FileCell: View {
    let file: LibraryFile
    let act: (FileJob.Kind) -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        FileTap(file: file, act: act) { picked in
            VStack(alignment: .leading, spacing: 8) {
                FileThumb(file: file, height: 98)
                    .overlay { if picked == true { RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(theme.accent, lineWidth: 2.5) } }
                    .overlay(alignment: .topLeading) { if let picked { CheckMark(on: picked).background(theme.base.opacity(0.6), in: RoundedRectangle(cornerRadius: 9, style: .continuous)).padding(9) } }
                VStack(alignment: .leading, spacing: 1) {
                    // Room for both lines in every cell, so that a row of them is one line.
                    Text(file.shown).type(.label).fontWeight(.semibold).lineLimit(2, reservesSpace: true).truncationMode(.middle).multilineTextAlignment(.leading)
                    // A date beside it wouldn't fit; the order says it, and the menu of the file.
                    Text(Format.bytes(file.size)).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(1)
                }
                .padding(.leading, 2)
                .padding(.trailing, picked == nil ? 34 : 0)
            }
        } more: {
            IconButton("more", t("Options: {name}", ["name": file.shown]), kind: .bare, size: 20) { act(.menu) }.offset(x: 10, y: 4)
        }
    }
}

/// The same in a line of the list.
struct FileRow: View {
    let file: LibraryFile
    let act: (FileJob.Kind) -> Void
    /// Another way to open it than over the whole app.
    var open: (() -> Void)?
    var last = false
    @Environment(\.theme) private var theme

    var body: some View {
        FileTap(file: file, act: act, open: open) { picked in
            HStack(spacing: 12) {
                if let picked { CheckMark(on: picked) }
                FileThumb(file: file, width: 52, height: 52, radius: 14)
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.isFolder ? FolderList.name(file.path) : file.shown).type(.strong).lineLimit(2).truncationMode(.middle)
                    Text(Format.line(file.duration.map { Format.clock($0) }, file.isFolder && file.size == 0 ? nil : Format.bytes(file.size), Format.date(file.changedAt))).type(.caption, digits: true).foregroundStyle(theme.text2)
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.trailing, picked == nil ? 38 : 0)
            }
            .padding(.vertical, 7)
        } more: {
            IconButton("more", t("Options: {name}", ["name": file.shown]), kind: .bare, size: 20) { act(.menu) }.offset(x: 10).frame(maxHeight: .infinity)
        }
        .overlay(alignment: .bottom) { if !last { Hairline().padding(.leading, 64) } }
    }
}

/// Tap opens or picks, holding begins to pick, and the button at the side has the rest.
private struct FileTap<Face: View, More: View>: View {
    let file: LibraryFile
    let act: (FileJob.Kind) -> Void
    var open: (() -> Void)?
    /// nil: nothing is being picked.
    @ViewBuilder let face: (Bool?) -> Face
    @ViewBuilder let more: More
    /// The finger that has begun to pick.
    @State private var held: TimeInterval?
    @Environment(Navigation.self) private var nav

    private var shelf: Shelf { .shared }

    var body: some View {
        let picks = shelf.picking && open == nil
        let picked = picks ? shelf.picked.contains(file.path) : nil
        Button {
            // The end of holding is a tap too.
            if Finger.held, held == Finger.last?.down { return }
            if picks {
                shelf.toggle(file.path)
            } else if Finger.held, open == nil {
                hold()
            } else if file.kind == .archive {
                // There is nothing to look at in it, only things to do.
                act(.menu)
            } else if let open {
                open()
            } else {
                nav.cover = .player(file.path)
            }
        } label: {
            face(picked).contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.98))
        .simultaneousGesture(
            LongPressGesture(minimumDuration: Finger.hold).onEnded { _ in if !picks, open == nil { hold() } }
        )
        .accessibilityElement()
        .accessibilityLabel(Format.line(file.shown, file.duration.map { Format.clock($0) }, Format.bytes(file.size), Format.date(file.changedAt)))
        .accessibilityAddTraits(picked == true ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction(named: t("Options: {name}", ["name": file.shown])) { act(.menu) }
        .accessibilityIdentifier("file.\(file.name)")
        .overlay(alignment: .bottomTrailing) { if !picks { more } }
    }

    private func hold() {
        held = Finger.last?.down
        Haptics.shared.play(.hold)
        shelf.pick(file.path)
    }
}

/// What can be done with the picked files, in the place of the app's bar.
private struct PickedFiles: View {
    let files: [LibraryFile]
    @Binding var job: FileJob?
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        let on = !files.isEmpty
        HStack(spacing: 0) {
            ShareLink(items: files.map { URL(fileURLWithPath: $0.path) }) { face("share-up", t("Share")) }.accessibilityIdentifier("pick.share")
            button("send", t("Send")) { actions.send(files, nav: nav) }
            button("folder-open", t("Move")) { job = FileJob(.move, files) }
            button("delete", t("Delete")) { actions.delete(files: files) }.accessibilityIdentifier("pick.delete")
            button("more", t("More (menu)")) { job = FileJob(.menu, files) }
        }
        .disabled(!on)
        .opacity(on ? 1 : 0.45)
        .padding(.horizontal, 6)
        .frame(maxWidth: 480)
        .frame(height: 70)
        .floats(radius: 26)
        .padding(.horizontal, 16)
    }

    private func button(_ icon: String, _ title: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) { face(icon, title) }.buttonStyle(PressStyle()).accessibilityLabel(title)
    }

    private func face(_ icon: String, _ title: String) -> some View {
        VStack(spacing: 4) {
            Icon(icon, size: 23, grows: false)
            Text(title).type(.tiny, most: 1.1, still: true).lineLimit(1).minimumScaleFactor(0.75)
        }
        .foregroundStyle(theme.text)
        .frame(maxWidth: .infinity, minHeight: 58)
        .contentShape(Rectangle())
    }
}

/// The shape of the screen while the files are read, after a moment.
private struct FilesSkeleton: View {
    @State private var late = false
    @Environment(\.theme) private var theme

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 148), spacing: 12)], spacing: 18) {
            ForEach(0..<6, id: \.self) { _ in
                VStack(alignment: .leading, spacing: 9) {
                    RoundedRectangle(cornerRadius: 18, style: .continuous).fill(theme.control).frame(height: 98)
                    Capsule().fill(theme.controlPressed).frame(width: 110, height: 11)
                    Capsule().fill(theme.control).frame(width: 70, height: 9)
                }
            }
        }
        .padding(.top, 60)
        .opacity(late ? 1 : 0)
        .task {
            try? await Task.sleep(for: .milliseconds(300))
            withAnimation(.easeOut(duration: 0.2)) { late = true }
        }
        .accessibilityElement()
        .accessibilityLabel(t("Loading…"))
    }
}

/// Goes to the very beginning with every new `turn`. A view to go to can end under the margin that the header
/// takes from the content, so newer systems are asked for the edge itself.
private struct ToTop: ViewModifier {
    let turn: Int
    let old: () -> Void
    @Environment(\.calm) private var calm

    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content.modifier(ToEdge(turn: turn))
        } else {
            content.onChange(of: turn) { withAnimation(Moves.change(calm)) { old() } }
        }
    }
}

@available(iOS 18, *)
private struct ToEdge: ViewModifier {
    let turn: Int
    @State private var place = ScrollPosition()
    @Environment(\.calm) private var calm

    func body(content: Content) -> some View {
        content.scrollPosition($place).onChange(of: turn) { withAnimation(Moves.change(calm)) { place.scrollTo(edge: .top) } }
    }
}
