import PrismCore
import PrismShared
import SwiftUI

nonisolated extension String {
    /// Names and paths in torrents and archives come from strangers and can have tens of thousands of
    /// letters. Text lays all of them out also when it shows two lines, and the screen stands still.
    var short: String { utf8.count > 600 ? prefix(200) + "…" + suffix(200) : self }
}

/// Files in folders with a mark at each, for a torrent, a model or a ZIP.
nonisolated struct FileTree: Equatable, Sendable {
    struct Entry: Equatable, Sendable {
        var id: UInt32
        /// "Season 1/Episode 2.mkv"
        var path: String
        var size: UInt64
        var icon: String
        var tint: String
    }

    struct Node: Identifiable, Equatable, Sendable {
        /// The path; a folder's ends with "/".
        var id: String
        var name: String
        var depth: Int
        var size: UInt64
        /// nil: a folder.
        var file: Entry?
        /// The files in it, or the file itself.
        var inside: [UInt32]
    }

    /// Folders before files, each in the order people read names in; everything unfolded.
    private(set) var nodes: [Node] = []
    let total: UInt64

    init(_ entries: [Entry]) {
        final class Folder {
            var folders: [String: Folder] = [:]
            var files: [(String, Entry)] = []
        }
        let root = Folder()
        for e in entries {
            var at = root
            let parts = Self.parts(e.path)
            for p in parts.dropLast() {
                if let next = at.folders[p] { at = next } else {
                    let new = Folder()
                    at.folders[p] = new
                    at = new
                }
            }
            at.files.append((parts.last ?? e.path, e))
        }
        var all: [Node] = []
        func order(_ a: String, _ b: String) -> Bool { a.localizedStandardCompare(b) == .orderedAscending }
        func walk(_ f: Folder, _ prefix: String, _ depth: Int) {
            for name in f.folders.keys.sorted(by: order) {
                guard let child = f.folders[name] else { continue }
                let id = prefix + name + "/"
                let at = all.count
                all.append(Node(id: id, name: name, depth: depth, size: 0, file: nil, inside: []))
                walk(child, id, depth + 1)
                let files = all[(at + 1)...].compactMap(\.file)
                all[at].inside = files.map(\.id)
                all[at].size = files.reduce(0) { $0 &+ $1.size }
            }
            for (name, e) in f.files.sorted(by: { order($0.0, $1.0) }) {
                all.append(Node(id: "\(prefix)\(name)#\(e.id)", name: name, depth: depth, size: e.size, file: e, inside: [e.id]))
            }
        }
        walk(root, "", 0)
        // A torrent is usually one folder with everything in it: that one says nothing.
        if let first = all.first, first.file == nil, first.inside.count == entries.count {
            all.removeFirst()
            all = all.map { n in
                var n = n
                n.depth -= 1
                return n
            }
        }
        nodes = all
        total = entries.reduce(0) { $0 &+ $1.size }
    }

    /// How deep it goes. A path may have tens of thousands of folders; what is deeper stands in one of them.
    static let deepest = 30

    static func parts(_ path: String) -> [String] {
        let all = path.replacingOccurrences(of: "\\", with: "/").split(separator: "/")
        guard all.count > deepest + 1, let last = all.last else { return all.map(String.init) }
        return all.prefix(deepest - 1).map(String.init) + ["…", String(last)]
    }

    /// What is on the screen when some folders are folded.
    func visible(folded: Set<String>) -> [Node] {
        guard !folded.isEmpty else { return nodes }
        var skip: Int?
        return nodes.filter { n in
            if let s = skip {
                if n.depth > s { return false }
                skip = nil
            }
            if n.file == nil, folded.contains(n.id) { skip = n.depth }
            return true
        }
    }

    func size(of picked: Set<UInt32>) -> UInt64 { nodes.compactMap(\.file).reduce(0) { picked.contains($1.id) ? $0 &+ $1.size : $0 } }

    /// Big trees begin with their folders folded, or the first screen would be one folder's files.
    var startsFolded: Set<String> { nodes.count > 60 ? Set(nodes.filter { $0.file == nil }.map(\.id)) : [] }
}

/// The tree with what is picked in it.
struct FileTreeView: View {
    let tree: FileTree
    /// All of it is here and nothing can be changed any more: no marks. Folders still open.
    var fixed = false
    @Binding var picked: Set<UInt32>
    @State private var folded: Set<String>
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    init(tree: FileTree, picked: Binding<Set<UInt32>>, fixed: Bool = false) {
        self.tree = tree
        self.fixed = fixed
        _picked = picked
        _folded = State(initialValue: tree.startsFolded)
    }

    var body: some View {
        LongList(tree.visible(folded: folded), id: \.id) { row($0) }
            .animation(Moves.change(calm), value: folded)
    }

    private func row(_ n: FileTree.Node) -> some View {
        let count = n.inside.count { picked.contains($0) }
        let on = count == n.inside.count && count > 0
        return HStack(spacing: 10) {
            Button { toggle(n, on) } label: {
                HStack(spacing: 10) {
                    if !fixed { CheckMark(on: count > 0).opacity(on || count == 0 ? 1 : 0.55) }
                    if let f = n.file { Icon(f.icon.known, size: 20).foregroundStyle(theme.type(f.tint)) } else { Icon("folder", size: 20).foregroundStyle(theme.text2) }
                    VStack(alignment: .leading, spacing: 1) {
                        Text(n.name.short).type(.label).lineLimit(2).truncationMode(.middle)
                        Text(n.file == nil ? Format.line(fixed ? t("{count} files", ["count": n.inside.count]) : t("{count} of {total}", ["count": count, "total": n.inside.count]), Format.bytes(n.size)) : Format.bytes(n.size))
                            .type(.caption, digits: true).foregroundStyle(theme.text2)
                    }
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .allowsHitTesting(!fixed)
            .accessibilityElement()
            .accessibilityLabel(Format.line(n.name, Format.bytes(n.size)))
            .accessibilityAddTraits(fixed ? [] : on ? [.isButton, .isSelected] : .isButton)
            if n.file == nil {
                let shut = folded.contains(n.id)
                IconButton("chevron-down", shut ? t("Unfold {name}", ["name": n.name]) : t("Fold {name}", ["name": n.name]), kind: .bare) {
                    if folded.remove(n.id) == nil { folded.insert(n.id) }
                }
                .rotationEffect(.degrees(shut ? -90 : 0))
            }
        }
        .padding(.leading, CGFloat(min(n.depth, 6)) * 18)
        .frame(minHeight: 52)
    }

    private func toggle(_ n: FileTree.Node, _ on: Bool) { if on { picked.subtract(n.inside) } else { picked.formUnion(n.inside) } }
}
