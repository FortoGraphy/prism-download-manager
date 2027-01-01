import PrismCore
import PrismShared
import SwiftUI

/// Going through a site and collecting the files its pages link to.
@Observable
final class GrabForm {
    var url = ""
    var depth = 2.0
    var scope = GrabScope.site
    /// `Category.id`; none: every file that isn't a page.
    var kinds: Set<String> = []
    var embedded = false
    var keepFolders = true
    var at = Start.now

    private(set) var project: String?
    private(set) var running = false
    private(set) var pages: UInt32 = 0
    private(set) var waiting: UInt32 = 0
    private(set) var files: [GrabFile] = []
    var picked: Set<String> = []
    private(set) var problem: Problem?
    /// At least one page was read. Without it "no files" would be a wrong answer.
    private(set) var read = false
    /// Files come by hundreds; the screen is told a few times a second.
    @ObservationIgnored private var fresh: [GrabFile] = []
    @ObservationIgnored private var seen: Set<String> = []
    @ObservationIgnored private var flushing: Task<Void, Never>?
    /// What was said before the core's answer with the project's ID came.
    @ObservationIgnored private var early: [(String, GrabUpdate)] = []
    /// Which search it is; the answer to one that was stopped comes too late.
    @ObservationIgnored private var search = 0

    /// Bytes of the picked files, as far as they are known.
    var size: UInt64 { files.reduce(0) { picked.contains($1.url) ? $0 &+ ($1.size ?? 0) : $0 } }

    func start(_ store: PrismStore) async {
        guard !running else { return }
        problem = nil
        pages = 0
        waiting = 0
        files = []
        picked = []
        seen = []
        early = []
        read = false
        running = true
        search += 1
        let mine = search
        let address = url.trimmingCharacters(in: .whitespacesAndNewlines)
        let request = GrabRequest(
            project: project, url: address.contains("://") ? address : "https://" + address, depth: UInt32(depth), scope: scope,
            extensions: store.categories.filter { kinds.contains($0.id) }.flatMap(\.extensions), embedded: embedded
        )
        do {
            let p = try await store.ready().grabStart(request: request, session: nil)
            guard running, mine == search else {
                store.core?.grabStop(project: p.id)
                return
            }
            project = p.id
            let missed = early
            early = []
            for (id, u) in missed { hear(id, u) }
        } catch {
            guard mine == search else { return }
            running = false
            problem = Problem(error)
        }
    }

    func hear(_ id: String, _ u: GrabUpdate) {
        guard running else { return }
        guard let project else { return early.append((id, u)) }
        guard id == project else { return }
        switch u {
        case .page(_, let n, let q):
            read = true
            (pages, waiting) = (n, q)
        case .found(let f):
            guard seen.insert(f.url).inserted else { return }
            fresh.append(f)
            if flushing == nil {
                flushing = Task { [weak self] in
                    try? await Task.sleep(for: .milliseconds(250))
                    self?.flush()
                }
            }
        case .finished(let n, _):
            pages = n
            waiting = 0
            running = false
            flush()
        }
    }

    private func flush() {
        flushing = nil
        guard !fresh.isEmpty else { return }
        files += fresh
        picked.formUnion(fresh.map(\.url))
        fresh = []
    }

    /// Over at once: the page that would hear the core say so may be gone by then.
    func stop(_ store: PrismStore) {
        guard running else { return }
        running = false
        waiting = 0
        flush()
        if let project { store.core?.grabStop(project: project) }
    }

    /// What an earlier run found.
    func show(_ p: GrabProject) {
        project = p.id
        url = p.url
        files = p.files
        picked = Set(p.files.map(\.url))
        read = true
        problem = nil
    }

    func back() {
        project = nil
        files = []
        picked = []
        pages = 0
    }

    func add(_ start: Start, _ store: PrismStore) async throws -> Int {
        guard let project else { return 0 }
        let urls = files.map(\.url).filter(picked.contains)
        return try await store.ready().grabDownload(project: project, urls: urls, keepFolders: keepFolders, start: start).count
    }
}

struct GrabFormView: View {
    @Bindable var form: GrabForm
    @State private var saved: [GrabProject] = []
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            if form.running || !form.files.isEmpty || form.project != nil { found } else { rules }
        }
        .task { for await case .grab(let id, let update) in store.events() { form.hear(id, update) } }
        .task {
            if let d = store.settings?.value(at: "grabber", "defaultDepth") as? Int { form.depth = Double(d) }
            saved = (try? await store.run { $0.grabProjects() }) ?? []
        }
        .onDisappear { form.stop(store) }
    }

    @ViewBuilder private var rules: some View {
        Text(t("Prism goes through the pages from this address and lists the files they link to.")).type(.body).foregroundStyle(theme.text2)
        Field(t("Start page"), prompt: "https://", text: $form.url, icon: "globe", problem: form.problem.map { t($0.text) }, plain: true, keyboard: .URL, submit: .go) {
            Task { await form.start(store) }
        }
        .accessibilityIdentifier("grab.url")
        group(t("File types to collect")) {
            Flow {
                Chip(t("All"), on: form.kinds.isEmpty) { form.kinds = [] }
                ForEach(store.categories.filter { !$0.extensions.isEmpty }, id: \.id) { c in
                    Chip(displayName(c.name), icon: c.icon.known, on: form.kinds.contains(c.id)) { if form.kinds.remove(c.id) == nil { form.kinds.insert(c.id) } }
                }
            }
        }
        ValueSlider(t("Link depth"), value: $form.depth, range: 0...10, step: 1) { String(Int($0)) }
        group(t("Follow links on")) {
            Flow {
                ForEach([(GrabScope.folder, t("This folder")), (.site, t("Same host")), (.domain, t("Same site")), (.anywhere, t("Any site"))], id: \.1) { s in
                    Chip(s.1, on: form.scope == s.0) { form.scope = s.0 }
                }
            }
        }
        SwitchRow(title: t("Include embedded media"), on: $form.embedded)
        if !saved.isEmpty {
            group(t("Found earlier")) {
                VStack(spacing: 0) {
                    ForEach(saved, id: \.id) { p in
                        HStack(spacing: 0) {
                            ListRow(p.name, detail: Format.line(t("{count} files", ["count": p.files.count]), Format.date(p.updatedAt)), icon: "globe", action: { form.show(p) })
                            IconButton("trash", t("Delete {name}", ["name": p.name]), kind: .bare) {
                                if await actions.attempt({ try await store.run { try $0.grabDelete(project: p.id) } }) { saved.removeAll { $0.id == p.id } }
                            }
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder private var found: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(form.url).type(.strong).lineLimit(2).truncationMode(.middle)
            if form.running { ProgressBeam(fraction: nil) }
            Text(Format.line(
                form.pages > 0 ? "\(t("Pages scanned")): \(form.pages)" : nil, form.waiting > 0 ? "\(t("In queue")): \(form.waiting)" : nil,
                form.files.isEmpty ? nil : t("{count} files", ["count": form.files.count])
            ))
            .type(.caption, digits: true).foregroundStyle(theme.text2)
        }
        if form.running {
            ActionButton(t("Stop"), icon: "close", kind: .secondary, small: true) { form.stop(store) }
        } else {
            ActionButton(t("Another search"), icon: "search", kind: .secondary, small: true) {
                form.back()
                saved = (try? await store.run { $0.grabProjects() }) ?? []
            }
        }
        if form.files.isEmpty {
            if form.running {} else if !form.read {
                EmptyState(t("The page couldn't be loaded"), text: t("Check the address and your connection."), button: (t("Try again"), "retry", { await form.start(store) }))
            } else { EmptyState(t("No files found"), text: t("Try a greater depth, other file types or a wider area.")) }
        } else {
            SwitchRow(title: t("Keep the site’s folder structure"), on: $form.keepFolders).warnsAboutSpace(form.size)
            WhenRow(at: $form.at)
            PickedLine(picked: form.picked.count, of: form.files.count, size: form.size) {
                form.picked = form.picked.count == form.files.count ? [] : Set(form.files.map(\.url))
            }
            LongList(form.files, id: \.url) { f in
                PickRow(title: f.fileName, detail: Format.line(f.size.map { Format.bytes($0) }, URL(string: f.url)?.host()), on: form.picked.contains(f.url)) {
                    Icon(f.icon.known, size: 20).foregroundStyle(theme.type(f.tint))
                } toggle: {
                    if form.picked.remove(f.url) == nil { form.picked.insert(f.url) }
                }
            }
        }
    }

    private func group(_ title: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).type(.caption).foregroundStyle(theme.text2).accessibilityAddTraits(.isHeader)
            content()
        }
    }
}
