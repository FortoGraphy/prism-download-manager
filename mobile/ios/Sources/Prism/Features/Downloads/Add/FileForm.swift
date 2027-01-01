import PrismCore
import PrismShared
import SwiftUI

/// One file: what the server says about it and what the user wants with it.
@Observable
final class FileForm: Identifiable {
    let url: String
    private(set) var capture: Capture?
    private(set) var problem: Problem?
    var name = "" { didSet { if name != oldValue, !filling { renamed = true } } }
    var folder: String?
    var category: String?
    var wifiOnly = false
    var at = Start.now
    /// What was tapped about mobile data.
    var data = MobileAnswer.unsaid
    var extract = false
    var conflict = Conflict.rename
    var user = ""
    var password = ""
    @ObservationIgnored private var renamed = false
    @ObservationIgnored private var filling = false
    @ObservationIgnored private var done = false

    /// "More options" are open.
    var more = false

    init(url: String) { self.url = url }

    init(_ c: Capture) {
        url = c.url
        take(c)
    }

    var isArchive: Bool { Self.archive((name.isEmpty ? capture?.fileName ?? "" : name)) }
    /// The server answers with a torrent, whatever the address looks like: what is in it is the question.
    var isTorrent: Bool { capture.map { !$0.probing && $0.isTorrent } ?? false }
    /// A page came instead of a file.
    var isPage: Bool { capture.map { !$0.probing && $0.mime?.lowercased().hasPrefix("text/html") == true } ?? false }

    /// As `isArchiveName` in app/src/lib/archive.ts.
    nonisolated static func archive(_ name: String) -> Bool {
        name.range(of: #"\.(zip|7z|rar|tar|tgz|txz|tbz2?|tzst|tar\.(gz|xz|bz2|zst|zstd))$|\.(7z|zip)\.\d{3,}$|\.r\d\d$"#, options: [.regularExpression, .caseInsensitive]) != nil
    }

    func open(_ store: PrismStore) async {
        extract = store.settings?.value(at: "archives", "autoExtract") as? Bool ?? false
        guard capture == nil else { return }
        problem = nil
        let url = url
        await FileBin.shared.settle()
        do { take(try await store.run { try $0.captureOpen(url: url, session: nil) }) } catch { problem = Problem(error) }
    }

    /// The server has answered, maybe with another name.
    func hear(_ c: Capture) { if c.id == capture?.id { take(c) } }

    private func take(_ c: Capture) {
        capture = c
        guard !renamed else { return }
        filling = true
        name = c.fileName
        filling = false
    }

    func retry(_ store: PrismStore) { if let id = capture?.id { store.core?.captureRetry(id: id) } }

    func add(_ start: Start, _ store: PrismStore) async throws -> Item {
        let core = try store.ready()
        if capture == nil { await open(store) }
        guard let c = capture else { throw problem ?? Problem(tk("Something went wrong")) }
        let own = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let item = try await core.captureConfirm(answer: CaptureAnswer(
            id: c.id, fileName: renamed && !own.isEmpty ? own : nil, saveDir: folder, category: category, description: nil, start: start,
            username: user.isEmpty ? nil : user, password: user.isEmpty ? nil : password, rememberDir: false,
            conflict: c.exists ? conflict : nil, wifiOnly: wifiOnly || data == .wait ? true : nil, extract: isArchive ? extract : nil, overMobile: data == .over
        ))
        done = true
        // Said right away, not when its event has come through all the others.
        Slip.shared.started([item])
        return item
    }

    /// The sheet is gone. Without a yes the server is let go.
    func close(_ store: PrismStore) {
        guard !done, let id = capture?.id, let core = store.core else { return }
        done = true
        Task.detached(priority: .utility) { core.captureCancel(id: id) }
    }
}

struct FileFormView: View {
    @Bindable var form: FileForm
    @State private var inside = false
    @State private var choosing = false
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let c = form.capture {
                head(c)
                notes(c)
                if c.exists {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(t("A file with this name already exists.")).type(.caption).foregroundStyle(theme.warning)
                        Segments(t("A file with this name already exists."), [.init(.rename, t("Rename the new file")), .init(.overwrite, t("Overwrite"))], value: $form.conflict)
                    }
                }
                Fold(title: t("More options"), need: c.size, open: $form.more) { options(c) }
            } else if let p = form.problem {
                ProblemState(problem: p) { _ in await form.open(store) }
            } else {
                SkeletonRows(count: 2)
            }
        }
        .task { await form.open(store) }
        .task { for await case .captureUpdated(let c) in store.events() { form.hear(c) } }
        .onDisappear { form.close(store) }
        .sheet(isPresented: $inside) { if let c = form.capture { ZipPanel(capture: c) } }
        .sheet(isPresented: $choosing) {
            if let c = form.capture {
                ChoicePanel(
                    title: t("Category"),
                    options: store.openCategories.sorted { $0.position < $1.position }.map { .init(value: $0.id, title: displayName($0.name), icon: $0.icon.known) },
                    now: form.category ?? c.category
                ) { id in
                    form.category = id
                    return true
                }
            }
        }
    }

    /// Prism decides all of this well by itself, so it waits under one heading.
    @ViewBuilder private func options(_ c: Capture) -> some View {
        Field(t("File name"), text: $form.name, icon: "rename").accessibilityIdentifier("add.name")
        Card(padding: 0) {
            VStack(spacing: 0) {
                FolderRow(folder: $form.folder, usual: usual(c))
                RowLine()
                ValueRow(title: t("Category"), value: store.category(form.category ?? c.category).map { displayName($0.name) } ?? "–", icon: "tag") { choosing = true }
                if c.zip {
                    RowLine()
                    ValueRow(title: t("What’s inside"), value: t("Look into the ZIP before downloading it"), icon: "file-archive") { inside = true }
                }
                RowLine()
                WhenRow(at: $form.at)
                RowLine()
                SwitchRow(title: t("Wi-Fi only"), icon: "wifi", on: $form.wifiOnly)
                if form.isArchive {
                    RowLine()
                    SwitchRow(title: t("Extract when it finishes"), icon: "file-archive", on: $form.extract)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 4)
        }
    }

    private func head(_ c: Capture) -> some View {
        HStack(spacing: 14) {
            IconTile(c.icon.known, tint: theme.type(c.tint))
            VStack(alignment: .leading, spacing: 2) {
                Text(form.name.isEmpty ? c.fileName : form.name).type(.strong).lineLimit(3).truncationMode(.middle)
                Text(Format.line(c.size.map { Format.bytes($0) } ?? (c.probing ? t("Asking the server…") : c.quality == nil ? t("Size unknown") : nil), c.quality, c.host))
                    .type(.caption, digits: true).foregroundStyle(theme.text2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if c.probing { ProgressView().accessibilityHidden(true) }
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func notes(_ c: Capture) -> some View {
        if !form.isPage, let id = c.already, let item = store.item(id) {
            Note(text: t("Already in your list: {name} ({status})", ["name": item.title, "status": item.look().title]))
        }
        if c.needsAuth {
            VStack(alignment: .leading, spacing: 10) {
                Text(t("{host} wants a user name and password.", ["host": c.host])).type(.body).foregroundStyle(theme.text2)
                Field(t("User name"), text: $form.user, icon: "user", plain: true, submit: .next)
                Field(t("Password"), text: $form.password, icon: "lock", secret: true)
            }
        } else if form.isPage {
            Note(text: t("This is a web page, not a file. What it plays or offers can be downloaded in Prism Browser."))
        } else if let p = c.problem {
            Note(icon: "warning", tone: .warning, text: t(p))
        }
    }

    private func usual(_ c: Capture) -> String {
        guard let own = form.category, own != c.category, let cat = store.category(own) else { return FolderTree.downloads.title(c.saveDir) }
        return cat.saveDir.map { FolderTree.downloads.title($0) } ?? "\(FolderTree.downloads.title(store.settings?.downloadDir ?? "")) › \(displayName(cat.name))"
    }
}

/// "What's inside": the files of a ZIP that is still on the server. One of them can be taken alone.
struct ZipPanel: View {
    let capture: Capture
    @State private var running: [UInt32: Double] = [:]
    @State private var here: [UInt32: String] = [:]
    /// Stopped by the user: its end isn't an error.
    @State private var stopped: Set<UInt32> = []
    @State private var search = ""
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(t("What’s inside"), height: .tall) {
            Loading(id: capture.id) { try await store.ready().zipContents(captureId: capture.id) } content: { all in
                let shown = search.isEmpty ? all : all.filter { $0.path.localizedCaseInsensitiveContains(search) }
                Text(Format.line(t("{count} files", ["count": all.count]), Format.bytes(all.reduce(0) { $0 &+ $1.size }))).type(.caption, digits: true).foregroundStyle(theme.text2)
                if all.count > 12 { SearchField(t("Search"), text: $search) }
                LongList(shown, id: \.index) { row($0) }
            } skeleton: { SkeletonRows(count: 5) }
        }
        .task {
            for await case .zipProgress(let id, let index, let done, let total) in store.events() where id == capture.id {
                if running[index] != nil { running[index] = total > 0 ? Double(done) / Double(total) : 0 }
            }
        }
        .onDisappear { for i in running.keys { cancel(i) } }
    }

    private func row(_ e: ZipEntry) -> some View {
        HStack(spacing: 12) {
            Icon("file", size: 20).foregroundStyle(theme.text2)
            VStack(alignment: .leading, spacing: 2) {
                Text(e.path.short).type(.label).lineLimit(2).truncationMode(.middle)
                if let f = running[e.index] { ProgressBeam(fraction: f, height: 4) } else {
                    Text(Format.line(Format.bytes(e.size), e.encrypted ? t("Needs a password") : nil, here[e.index] == nil ? nil : t("Downloaded"))).type(.caption, digits: true)
                        .foregroundStyle(theme.text2)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if let path = here[e.index] {
                ShareLink(item: URL(fileURLWithPath: path)) { IconPlate(icon: "share-up", kind: .bare) }.accessibilityLabel(t("Share"))
            } else if running[e.index] != nil {
                IconButton("close", t("Cancel"), kind: .bare) { cancel(e.index) }
            } else if e.extractable {
                IconButton("download", "\(t("Download just this file")): \(e.path.short)", kind: .bare) { Task { await take(e) } }
            }
        }
        .frame(minHeight: 54)
    }

    private func cancel(_ index: UInt32) {
        stopped.insert(index)
        store.core?.zipCancel(captureId: capture.id, index: index)
    }

    private func take(_ e: ZipEntry) async {
        guard running[e.index] == nil else { return }
        running[e.index] = 0
        stopped.remove(e.index)
        do { here[e.index] = try await store.ready().zipExtract(captureId: capture.id, index: e.index, dir: nil) } catch {
            if !stopped.contains(e.index) { actions.notices.fail(error) }
        }
        running[e.index] = nil
    }
}
