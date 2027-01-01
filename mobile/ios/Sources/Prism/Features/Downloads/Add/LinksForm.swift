import PrismCore
import PrismShared
import SwiftUI

/// Many links at once: which of them, and under what names.
@Observable
final class LinksForm: Identifiable {
    private let urls: [String]
    private(set) var batch: Batch?
    private(set) var problem: Problem?
    var picked: Set<String> = []
    /// What the server said about sizes; 0: nothing.
    private(set) var sizes: [String: UInt64] = [:]
    var names: [String: String] = [:]
    /// Only files of this kind (`Link.tint`) are shown and picked.
    var kind: String? { didSet { if kind != oldValue { picked = Set(shown.map(\.url)) } } }
    var folder: String?
    var wifiOnly = false
    var at = Start.now
    /// "More options" are open.
    var more = false
    /// What was tapped about mobile data.
    var data = MobileAnswer.unsaid
    @ObservationIgnored private var done = false
    @ObservationIgnored private var fresh: [String: UInt64] = [:]
    @ObservationIgnored private var showing: Task<Void, Never>?

    init(urls: [String]) { self.urls = urls }

    init(_ b: Batch) {
        urls = b.links.map(\.url)
        take(b)
    }

    private func take(_ b: Batch) {
        batch = b
        picked = Set(b.links.map(\.url))
        for l in b.links { if let s = l.size { sizes[l.url] = s } }
    }

    var links: [PrismCore.Link] { batch?.links ?? [] }
    var shown: [PrismCore.Link] { kind.map { k in links.filter { $0.tint == k } } ?? links }
    var kinds: [String] { links.reduce(into: []) { if !$0.contains($1.tint) { $0.append($1.tint) } } }
    /// Of the picked ones, as far as it is known.
    var size: UInt64 { picked.reduce(0) { $0 &+ (sizes[$1] ?? 0) } }

    func open(_ store: PrismStore) async {
        if batch == nil {
            problem = nil
            let urls = urls
            await FileBin.shared.settle()
            do { take(try await store.run { $0.batchOpen(urls: urls, pageUrl: nil) }) } catch { return problem = Problem(error) }
        }
        await measure(store)
    }

    /// Asks for the sizes, a few at a time, and not for thousands of them.
    private func measure(_ store: PrismStore) async {
        guard let core = store.core, let id = batch?.id else { return }
        let left = links.map(\.url).filter { sizes[$0] == nil }.prefix(120)
        await withTaskGroup(of: (String, UInt64?).self) { group in
            var next = left.makeIterator()
            func more() {
                if let url = next.next() { group.addTask { (url, await core.batchSize(id: id, url: url)) } }
            }
            for _ in 0..<4 { more() }
            for await (url, size) in group {
                if Task.isCancelled { return group.cancelAll() }
                measured(url, size ?? 0)
                more()
            }
        }
    }

    /// The answers that came shortly after each other are shown at once: each changes the whole sheet.
    private func measured(_ url: String, _ size: UInt64) {
        fresh[url] = size
        guard showing == nil else { return }
        showing = Task {
            try? await Task.sleep(for: .milliseconds(250))
            showing = nil
            sizes.merge(fresh) { $1 }
            fresh = [:]
        }
    }

    func add(_ start: Start, _ store: PrismStore) async throws -> Int {
        let core = try store.ready()
        guard let b = batch else { throw problem ?? Problem(tk("Something went wrong")) }
        let urls = links.map(\.url).filter(picked.contains)
        guard !urls.isEmpty else { throw Problem(tk("Pick at least one link.")) }
        let own = names.filter { picked.contains($0.key) }
        // The names and the start go along with it: without a connection a link only waits to be read, and
        // nothing about it could be changed afterwards.
        let items = try await core.batchConfirm(
            id: b.id, urls: urls, saveDir: folder, start: start, wifiOnly: wifiOnly || data == .wait ? true : nil,
            names: own.isEmpty ? nil : own, overMobile: data == .over
        )
        done = true
        Slip.shared.started(items)
        return items.count
    }

    func close(_ store: PrismStore) {
        guard !done, let id = batch?.id, let core = store.core else { return }
        done = true
        Task.detached(priority: .utility) { core.batchCancel(id: id) }
    }
}

struct LinksFormView: View {
    @Bindable var form: LinksForm
    @State private var renaming: Renaming?
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    private struct Renaming: Identifiable {
        var id: String
        var name: String
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if form.batch != nil {
                // A few are seen at once.
                if form.kinds.count > 1, form.links.count >= 8 {
                    ChipRow {
                        Chip(t("All"), count: form.links.count, on: form.kind == nil) { form.kind = nil }
                        ForEach(form.kinds, id: \.self) { k in
                            Chip(Self.name(k), count: form.links.count { $0.tint == k }, on: form.kind == k) { form.kind = k }
                        }
                    }
                }
                Fold(title: t("More options"), need: form.size, open: $form.more) {
                    Card(padding: 0) {
                        VStack(spacing: 0) {
                            FolderRow(folder: $form.folder, usual: t("By category"))
                            RowLine()
                            WhenRow(at: $form.at)
                            RowLine()
                            SwitchRow(title: t("Wi-Fi only"), icon: "wifi", on: $form.wifiOnly)
                        }
                        .padding(.horizontal, 16).padding(.vertical, 4)
                    }
                }
                PickedLine(picked: form.picked.count, of: form.shown.count, size: form.size) {
                    form.picked = form.picked.count == form.shown.count ? [] : Set(form.shown.map(\.url))
                }
                LongList(form.shown, id: \.url) { row($0) }
            } else if let p = form.problem {
                ProblemState(problem: p) { _ in await form.open(store) }
            } else {
                SkeletonRows(count: 4)
            }
        }
        .task { await form.open(store) }
        .onDisappear { form.close(store) }
        .sheet(item: $renaming) { r in
            WritePanel(t("Rename"), label: t("File name"), text: r.name, icon: "rename", picks: .name) { new in
                form.names[r.id] = new
                return nil
            }
        }
    }

    private func row(_ l: PrismCore.Link) -> some View {
        let name = form.names[l.url] ?? l.fileName
        return OneLink(url: l.url, name: name, icon: l.icon.known, tint: l.tint, size: form.sizes[l.url], on: form.picked.contains(l.url)) {
            if form.picked.remove(l.url) == nil { form.picked.insert(l.url) }
        } rename: {
            renaming = Renaming(id: l.url, name: name)
        }
        .equatable()
    }

    /// Drawn anew only when something about this one has changed: there can be hundreds.
    private struct OneLink: View, Equatable {
        let url: String
        let name: String
        let icon: String
        let tint: String
        let size: UInt64?
        let on: Bool
        let toggle: () -> Void
        let rename: () -> Void
        @Environment(\.theme) private var theme

        nonisolated static func == (a: Self, b: Self) -> Bool {
            a.url == b.url && a.name == b.name && a.icon == b.icon && a.tint == b.tint && a.size == b.size && a.on == b.on
        }

        var body: some View {
            HStack(spacing: 4) {
                PickRow(title: name, detail: Format.line(size.map { $0 > 0 ? Format.bytes($0) : t("Size unknown") }, URL(string: url)?.host()), on: on) {
                    Icon(icon, size: 20).foregroundStyle(theme.type(tint))
                } toggle: { toggle() }
                IconButton("rename", t("Rename {name}", ["name": name]), kind: .bare) { rename() }
            }
        }
    }

    static func name(_ tint: String) -> String {
        switch tint {
        case "type-video": t("Video")
        case "type-audio": t("Music")
        case "type-image": t("Images")
        case "type-document": t("Documents")
        case "type-archive": t("Compressed")
        case "type-program": t("Programs")
        default: t("Other")
        }
    }
}

/// "img[01-20].jpg": many addresses that differ in a number.
struct PatternForm: View {
    @Binding var text: String
    let problem: Problem?
    let done: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(t("Write the part that changes in square brackets. Zeros at the beginning are kept.")).type(.body).foregroundStyle(theme.text2)
            Field(
                t("Address pattern"), prompt: "https://example.com/img[01-20].jpg", text: $text, icon: "link", problem: problem.map { t($0.text) }, plain: true,
                lines: 1...4, single: true, keyboard: .URL, done: done
            )
            .accessibilityIdentifier("pattern.text")
            let some = Self.examples(text)
            if !some.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(some, id: \.self) { Text($0).type(.mono).foregroundStyle(theme.text2).lineLimit(1).truncationMode(.middle) }
                }
            }
        }
    }

    /// The first two and the last address, only to show what the brackets do; the core makes them.
    nonisolated static func examples(_ pattern: String) -> [String] {
        guard let r = pattern.range(of: #"\[(\d{1,9})-(\d{1,9})\]"#, options: .regularExpression) else { return [] }
        let ends = pattern[r].dropFirst().dropLast().split(separator: "-")
        guard ends.count == 2, let a = Int(ends[0]), let b = Int(ends[1]), b > a else { return [] }
        let width = ends[0].hasPrefix("0") ? ends[0].count : 0
        func at(_ n: Int) -> String {
            let digits = String(n)
            return pattern.replacingOccurrences(of: pattern[r], with: String(repeating: "0", count: max(0, width - digits.count)) + digits)
        }
        return b - a > 2 ? [at(a), at(a + 1), "…", at(b)] : (a...b).map(at)
    }
}

/// Any text; every address in it counts.
struct ListForm: View {
    @Binding var text: String
    let problem: Problem?
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Field(t("Paste links, one per line"), prompt: "https://", text: $text, problem: problem.map { t($0.text) }, plain: true, lines: 5...12, keyboard: .URL)
                .accessibilityIdentifier("list.text")
            Text(t("Any text — every http(s), ftp and magnet address found is added.")).type(.caption).foregroundStyle(theme.text2)
            PasteButton(payloadType: String.self) { texts in Task { @MainActor in text += (text.isEmpty ? "" : "\n") + texts.joined(separator: "\n") } }
                .buttonBorderShape(.capsule)
        }
    }
}
