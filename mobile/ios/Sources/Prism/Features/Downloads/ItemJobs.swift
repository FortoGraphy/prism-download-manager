import PrismCore
import PrismShared
import SwiftUI

/// Something to be done with one or more downloads that needs a sheet first.
struct ItemJob: Identifiable, Equatable {
    enum Kind: Hashable {
        case delete, again, rename, move, address, signIn, archivePassword, queue, category, limit, convert, shrink, note
    }

    var kind: Kind
    var items: [Item]
    var id: Kind { kind }

    init(_ kind: Kind, _ items: [Item]) {
        self.kind = kind
        self.items = items
    }
}

extension View {
    /// The sheets of `ItemJob`. Whoever has downloads to act on sets `job`.
    func itemJobs(_ job: Binding<ItemJob?>, done: @escaping (ItemJob.Kind) -> Void = { _ in }) -> some View {
        sheet(item: job) { j in
            ItemJobPanel(job: j) { done(j.kind) }.transformEnvironment(\.room) { $0.bar = 0 }.environment(\.column, nil)
        }
    }
}

private struct ItemJobPanel: View {
    let job: ItemJob
    let done: () -> Void

    var body: some View {
        if let first = job.items.first {
            switch job.kind {
            case .delete: DeletePanel(items: job.items, done: done)
            case .again: AgainPanel(items: job.items, done: done)
            case .rename: RenamePanel(item: first, done: done)
            case .move: MovePanel(items: job.items, done: done)
            case .address: AddressPanel(item: first, done: done)
            case .signIn: SignInPanel(item: first, done: done)
            case .archivePassword: ArchivePasswordPanel(item: first, done: done)
            case .queue: QueuePanel(items: job.items, done: done)
            case .category: CategoryPanel(items: job.items, done: done)
            case .limit: LimitPanel(items: job.items, done: done)
            case .convert: ConvertPanel(paths: [first.path], done: done)
            case .shrink: ShrinkPanel(path: first.path, done: done)
            case .note: NotePanel(item: first, done: done)
            }
        }
    }
}

// ----- what they do, also for the buttons that need no sheet

extension Actions {
    /// Changes something of a download. What the system has comes back first, or the change would
    /// be lost when it finishes.
    @discardableResult
    func change(_ item: Item, _ change: ItemChange) async -> Bool {
        var ok = false
        await ours([item.id]) { ok = await attempt { _ = try await core().changeItem(id: item.id, change: change) } }
        return ok
    }

    func core() throws -> Core {
        guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
        return core
    }

    func move(_ ids: [String], to dir: String) async -> Bool {
        var done = [UInt32]()
        let was = ids.compactMap(store.item).map { ($0.id, $0.path) }
        await ours(ids) { await attempt { done = try await core().moveItems(ids: ids, dir: dir) } }
        // What plays from them goes on.
        let now = was.compactMap { id, old in store.item(id).flatMap { $0.path == old ? nil : (old, $0.path) } }
        if !now.isEmpty { renamed(Dictionary(now) { $1 }) }
        guard done.count == 2 else { return false }
        if done[0] > 0 { notices.say(t("Moved: {count}", ["count": done[0]]), icon: "folder") }
        if done[1] > 0 {
            notices.say(t("Running and partly downloaded downloads, and torrents, stay in their folder."), icon: "info", tone: .info)
        }
        return true
    }

    /// From the beginning, over the old file.
    func again(_ ids: [String]) async {
        await ours(ids) {
            for id in ids {
                // A finished download keeps no sign-in; the browser may still have one.
                let item = store.item(id)
                let session = if let item, item.fromPrivateTab != true { await BrowserModel.signIn(for: item.url) } else { WebSession?.none }
                await attempt {
                    try await store.run {
                        if let session { try $0.downloadAgainWith(id: id, session: session) } else { try $0.downloadAgain(id: id) }
                    }
                }
            }
        }
    }

    func keep(_ ids: [String], _ on: Bool) async { await attempt { try await store.run { $0.setPinned(ids: ids, pinned: on) } } }

    /// "Extract here" of a download. What stops it is said, or asked for.
    func extract(_ item: Item, job: (ItemJob.Kind, [Item]) -> Void) async {
        guard let problem = await extract(path: item.path) else { return }
        if problem.fix == .archivePassword { job(.archivePassword, [item]) } else { notices.fail(problem) }
    }

    func copy(_ text: String, saying: String) {
        UIPasteboard.general.string = text
        // Prism itself has put it there: it isn't something to offer.
        Clipboard.shared.ours()
        notices.say(saying, icon: "copy")
    }

    /// What the button of an error does. `job` shows the sheets that some of them need.
    func repair(_ item: Item, nav: Navigation, job: (ItemJob.Kind, [Item]) -> Void) async {
        if item.proxyFails { return nav.open(settings: "connection") }
        switch item.fix {
        case .none, .retry: await start([item.id])
        case .freeSpace: nav.uncover(); nav.push(.screen("storage"))
        case .signIn: job(.signIn, [item])
        case .openBrowser:
            nav.openPage(item.referer ?? item.pageURL)
        case .changeAddress: job(.address, [item])
        case .restart: await again([item.id])
        case .chooseFolder: job(.move, [item])
        case .chooseQuality: await changeQuality(item, nav: nav)
        case .networkSettings: if let url = URL(string: UIApplication.openSettingsURLString) { await UIApplication.shared.open(url) }
        case .archivePassword: job(.archivePassword, [item])
        }
    }
}

extension ItemChange {
    /// Nothing changes; set what should.
    nonisolated static var nothing: ItemChange {
        ItemChange(
            fileName: nil, saveDir: nil, description: nil, category: nil, url: nil, connections: nil, speedLimit: nil, checksum: nil, username: nil,
            password: nil, wifiOnly: nil
        )
    }

    nonisolated static func with(_ set: (inout ItemChange) -> Void) -> ItemChange {
        var c = ItemChange.nothing
        set(&c)
        return c
    }
}

/// "“report.pdf”" or "3 downloads".
nonisolated func named(_ items: [Item]) -> String {
    items.count == 1 ? items[0].title : t("{count} downloads", ["count": items.count])
}

// ----- the sheets

/// Taking downloads off the list. Files stay unless the user says otherwise.
struct DeletePanel: View {
    let items: [Item]
    let done: () -> Void
    @State private var went = false
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        let trashed = items.allSatisfy(\.trashed)
        let trash = store.settings?.useTrash == true
        let files = items.contains { $0.status == .completed || $0.downloaded > 0 }
        Panel(trashed ? t("Delete permanently?") : trash ? t("Move to trash?") : t("Remove from the list?")) {
            VStack(alignment: .leading, spacing: 8) {
                Text(named(items)).type(.strong).lineLimit(3).truncationMode(.middle)
                Text(about(trashed: trashed, trash: trash)).type(.body).foregroundStyle(theme.text2)
                // The list comes back from the trash, files don't.
                if files, !trashed { Text(t("Deleted files can't be brought back.")).type(.caption).foregroundStyle(theme.text3) }
            }
        } footer: {
            VStack(spacing: 8) {
                if trashed {
                    ActionButton(t("Delete permanently"), icon: "delete", kind: .danger, wide: true) { await delete(files: true, forGood: true) }
                } else {
                    ActionButton(trash ? t("Move to trash") : t("Remove from the list"), icon: trash ? "trash" : "delete", wide: true) { await delete() }
                        .accessibilityIdentifier("delete.list")
                    if files {
                        ActionButton(t("Delete with files"), icon: "delete-completed", kind: .danger, wide: true) { await delete(files: true) }
                            .accessibilityIdentifier("delete.files")
                    }
                }
                ActionButton(t("Cancel"), kind: .ghost, wide: true) { dismiss.forSure() }
            }
        }
    }

    private func about(trashed: Bool, trash: Bool) -> String {
        if trashed { return t("The download and its file will be gone for good.") }
        let finished = items.contains { $0.status == .completed }
        if finished, items.count > 1 { return trash ? t("Finished files stay. You can restore the downloads from the trash.") : t("Finished files stay on the device.") }
        if finished { return trash ? t("The file stays. You can restore the download from the trash.") : t("The file stays on the device.") }
        return trash ? t("You can restore it from the trash.") : t("What is downloaded so far will be deleted.")
    }

    private func delete(files: Bool = false, forGood: Bool = false) async {
        guard !went else { return }
        went = true
        // The question goes first. The detail it was opened from goes with its download, and what is left
        // of the question would stand there with its buttons for a while.
        dismiss.forSure()
        try? await Task.sleep(for: .milliseconds(320))
        await actions.delete(items.map(\.id), files: files, forGood: forGood)
        done()
    }
}

struct AgainPanel: View {
    let items: [Item]
    let done: () -> Void
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(t("Download again?")) {
            Text(
                items.count == 1
                    ? t("“{name}” downloads again from the start, and the new file replaces the one on disk.", ["name": items[0].title])
                    : t("{count} downloads start again from the beginning, and the new files replace the ones on disk.", ["count": items.count])
            )
            .type(.body).foregroundStyle(theme.text2)
        } footer: {
            VStack(spacing: 8) {
                ActionButton(t("Download again"), icon: "download-again", wide: true) {
                    await actions.again(items.map(\.id))
                    dismiss.forSure()
                    done()
                }
                ActionButton(t("Cancel"), kind: .ghost, wide: true) { dismiss.forSure() }
            }
        }
    }
}

/// One line to write and a button. The error stands under the line.
struct WritePanel<Extra: View>: View {
    let title: String
    let label: String
    var icon: String?
    var button: String
    var secret = false
    var keyboard = UIKeyboardType.default
    var lines = 1...1
    var mayBeEmpty = false
    /// Below the field.
    @ViewBuilder var extra: Extra
    /// Returns what is wrong, or nil when it is done.
    let save: (String) async -> Problem?
    var picks = Field.Picks.nothing

    @State private var text: String
    private let first: String
    @State private var problem: Problem?
    @Environment(\.dismiss) private var dismiss

    init(
        _ title: String, label: String, text: String, icon: String? = nil, button: String = t("Save"), secret: Bool = false,
        keyboard: UIKeyboardType = .default, lines: ClosedRange<Int> = 1...1, mayBeEmpty: Bool = false, picks: Field.Picks = .nothing,
        @ViewBuilder extra: () -> Extra = { EmptyView() }, save: @escaping (String) async -> Problem?
    ) {
        self.title = title
        self.label = label
        self.icon = icon
        self.button = button
        self.secret = secret
        self.keyboard = keyboard
        self.lines = lines
        self.mayBeEmpty = mayBeEmpty
        self.picks = picks
        self.extra = extra()
        self.save = save
        first = text
        _text = State(initialValue: text)
    }

    var body: some View {
        Panel(title, keep: text != first) {
            field.accessibilityIdentifier("write.field")
            .onChange(of: text) { problem = nil }
            extra
        } footer: {
            ActionButton(button, wide: true) { await go() }
                .disabled(!mayBeEmpty && text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("write.save")
        }
    }

    private var field: Field {
        var f = Field(
            label, text: $text, icon: icon, problem: problem.map { t($0.text) }, plain: true, secret: secret, lines: lines, single: keyboard == .URL, keyboard: keyboard
        ) { Task { await go() } }
        (f.opens, f.picks) = (true, picks)
        return f
    }

    private func go() async {
        let new = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard mayBeEmpty || !new.isEmpty else { return }
        problem = await save(new)
        // What is under the sheet can change with the name (the page of a video); a plain `dismiss` wouldn't close it then.
        if problem == nil { dismiss.forSure() }
    }
}

struct RenamePanel: View {
    @Held var item: Item
    let done: () -> Void
    @Environment(Actions.self) private var actions

    var body: some View {
        WritePanel(t("Rename"), label: t("File name"), text: item.fileName, icon: "rename", picks: .name) { name in
            guard name != item.fileName else { return nil }
            var new: Item?
            let problem = await actions.trying([item.id]) { new = try await $0.changeItem(id: item.id, change: .with { $0.fileName = name }) }
            // What plays from it is called so, too.
            if let new, new.path != item.path { actions.renamed([item.path: new.path]) }
            return problem.also(done)
        }
    }
}

struct NotePanel: View {
    @Held var item: Item
    let done: () -> Void
    @Environment(Actions.self) private var actions

    var body: some View {
        WritePanel(t("Description"), label: t("Optional note"), text: item.description, lines: 2...6, mayBeEmpty: true) { note in
            await actions.trying([item.id]) { _ = try await $0.changeItem(id: item.id, change: .with { $0.description = note }) }.also(done)
        }
    }
}

struct AddressPanel: View {
    @Held var item: Item
    let done: () -> Void
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        WritePanel(
            t("Change address"), label: t("New address"), text: item.url, icon: "link", button: t("Use new address"), keyboard: .URL, lines: 1...6
        ) {
            Text(t("When a link has expired, get a new one from the same page. Prism continues where it stopped.")).type(.caption)
                .foregroundStyle(theme.text2)
        } save: { url in
            let id = item.id
            let start = item.status == .failed || item.status == .paused
            return await actions.trying([id]) {
                _ = try await $0.changeItem(id: id, change: .with { $0.url = url })
                if start { $0.startItems(ids: [id]) }
            }.also(done)
        }
    }
}

extension Actions {
    /// Like `attempt`, but the error comes back, for a sheet that shows it itself.
    func trying(_ ids: [String], _ body: @escaping (Core) async throws -> Void) async -> Problem? {
        var problem: Problem?
        await ours(ids) {
            do { try await body(core()) } catch { problem = Problem(error) }
        }
        return problem
    }
}

extension Optional where Wrapped == Problem {
    /// Runs `next` when nothing went wrong.
    func also(_ next: () -> Void) -> Problem? {
        if self == nil { next() }
        return self
    }
}

/// A server wants a name and a password.
struct SignInPanel: View {
    @Held var item: Item
    let done: () -> Void
    @State private var name = ""
    @State private var password = ""
    @State private var problem: Problem?
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(t("Sign in"), keep: !name.isEmpty || !password.isEmpty) {
            Text(t("{host} wants a user name and password.", ["host": item.host])).type(.body).foregroundStyle(theme.text2)
            Field(t("User name"), text: $name, icon: "user", plain: true, submit: .next)
            Field(t("Password"), text: $password, icon: "lock", problem: problem.map { t($0.text) }, secret: true) { Task { await go() } }
        } footer: {
            ActionButton(t("Sign in and download"), icon: "download", wide: true) { await go() }.disabled(name.isEmpty)
        }
    }

    private func go() async {
        guard !name.isEmpty else { return }
        let (id, name, password) = (item.id, name, password)
        problem = await actions.trying([id]) {
            _ = try await $0.changeItem(id: id, change: .with { $0.username = name; $0.password = password })
            $0.startItems(ids: [id])
        }
        if problem == nil {
            dismiss.forSure()
            done()
        }
    }
}

struct ArchivePasswordPanel: View {
    @Held var item: Item
    let done: () -> Void
    @State private var remember = true
    @Environment(Actions.self) private var actions

    var body: some View {
        WritePanel(t("Archive password"), label: t("Password"), text: "", icon: "lock", button: t("Extract"), secret: true) {
            Toggle(isOn: $remember) { Text(t("Remember it for the next archives")).type(.body) }.toggleStyle(.prism)
        } save: { password in
            await actions.extract(path: item.path, password: password, remember: remember).also(done)
        }
    }
}

/// One choice from a list, taken at once.
struct ChoicePanel<Value: Hashable & Sendable>: View {
    struct Option: Identifiable {
        var value: Value
        var title: String
        var detail: String?
        var icon: String
        var id: Value { value }
    }

    let title: String
    let options: [Option]
    /// nil: more than one of them is in use.
    let now: Value?
    let pick: @MainActor (Value) async -> Bool
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(title) {
            VStack(spacing: 0) {
                ForEach(options) { o in
                    OnceButton {
                        if o.value == now { return dismiss.forSure() }
                        if await pick(o.value) { dismiss.forSure() }
                    } label: { busy in
                        HStack(spacing: 12) {
                            IconTile(o.icon, tint: o.value == now ? theme.accent : theme.text2)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(o.title).type(.strong)
                                if let d = o.detail { Text(d).type(.caption).foregroundStyle(theme.text2) }
                            }
                            .multilineTextAlignment(.leading)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            if busy { ProgressView() } else if o.value == now { Icon("check", size: 20).foregroundStyle(theme.accent) }
                        }
                        .frame(minHeight: 60)
                        .contentShape(Rectangle())
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(o.value == now ? [.isButton, .isSelected] : .isButton)
                }
            }
        }
    }
}

struct QueuePanel: View {
    let items: [Item]
    let done: () -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    var body: some View {
        let used = Set(items.map { $0.queueId ?? "" })
        ChoicePanel(title: t("Move to queue"), options: options, now: used.count == 1 ? used.first : nil) { id in
            let ids = items.map(\.id)
            var ok = false
            await actions.ours(ids) { ok = await actions.attempt { try await store.run { $0.moveToQueue(ids: ids, queueId: id.isEmpty ? nil : id) } } }
            if ok { done() }
            return ok
        }
    }

    private var options: [ChoicePanel<String>.Option] {
        [.init(value: "", title: t("No queue"), detail: t("Starts as soon as there is room"), icon: "bolt")]
            + store.openQueues.sorted { $0.position < $1.position }.map { q in
                .init(
                    value: q.id, title: displayName(q.name),
                    detail: Format.line(t("{count} at a time", ["count": q.maxConcurrent]), q.running ? t("Running") : t("Stopped")), icon: "queue"
                )
            }
    }
}

struct CategoryPanel: View {
    let items: [Item]
    let done: () -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    var body: some View {
        let used = Set(items.map(\.category))
        ChoicePanel(
            title: t("Move to category"),
            options: store.openCategories.sorted { $0.position < $1.position }.map { .init(value: $0.id, title: displayName($0.name), icon: $0.icon.known) },
            now: used.count == 1 ? used.first : nil
        ) { id in
            for i in items where i.category != id { guard await actions.change(i, .with { $0.category = id }) else { return false } }
            done()
            return true
        }
    }
}

extension String {
    /// An icon's name from the core or from the user's own category; one Prism doesn't have
    /// becomes a tag.
    var known: String { self == "magnet" ? "torrent" : Glyph.exists(self) ? self : "tag" }
}

struct LimitPanel: View {
    let items: [Item]
    let done: () -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    var body: some View {
        let used = Set(items.map(\.speedLimit))
        let limits = Set((store.settings?.speedPresets ?? []) + used).filter { $0 > 0 }.sorted(by: >)
        ChoicePanel(
            title: t("Speed limit"),
            options: [.init(value: 0, title: t("No limit"), icon: "bolt")] + limits.map { .init(value: $0, title: Format.speed($0), icon: "speed-limiter") },
            now: used.count == 1 ? used.first : nil
        ) { (limit: UInt64) in
            for i in items where i.speedLimit != limit { guard await actions.change(i, .with { $0.speedLimit = limit }) else { return false } }
            done()
            return true
        }
    }
}
