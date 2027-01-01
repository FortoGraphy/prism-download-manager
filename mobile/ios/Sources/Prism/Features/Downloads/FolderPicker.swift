import Foundation
import PrismCore
import PrismShared
import SwiftUI

/// The folders downloads can go to: those in Prism's own place, which the Files app shows too.
/// (Another app's folder can't be written to while Prism is in the background.)
nonisolated struct FolderTree: Sendable {
    let root: URL

    struct Folder: Identifiable, Hashable, Sendable {
        var url: URL
        var depth: Int
        var id: String { url.path }
        var name: String { url.lastPathComponent }
    }

    /// Two levels are enough to choose from, and it stays quick with a big library.
    func read() -> [Folder] {
        var all: [Folder] = []
        func walk(_ url: URL, _ depth: Int) {
            guard depth < 3, all.count < 400 else { return }
            let keys: [URLResourceKey] = [.isDirectoryKey, .isPackageKey]
            let inside = (try? FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: keys, options: .skipsHiddenFiles)) ?? []
            for f in inside.sorted(by: { $0.lastPathComponent.localizedStandardCompare($1.lastPathComponent) == .orderedAscending }) {
                let v = try? f.resourceValues(forKeys: Set(keys))
                guard v?.isDirectory == true, v?.isPackage != true else { continue }
                all.append(Folder(url: f, depth: depth))
                walk(f, depth + 1)
            }
        }
        walk(root, 0)
        return all
    }

    func make(_ name: String, in folder: URL) throws -> URL {
        guard let name = Folders.safe(name.replacingOccurrences(of: "/", with: "-").trimmingCharacters(in: .whitespaces)), !name.hasPrefix(".") else {
            throw Problem("Give it a name.")
        }
        let new = folder.appendingPathComponent(name, isDirectory: true)
        try FileManager.default.createDirectory(at: new, withIntermediateDirectories: true)
        return new
    }

    /// "Prism › Video" for a path under the root; the last part for any other.
    func title(_ path: String) -> String {
        let base = root.standardizedFileURL.path
        let url = URL(fileURLWithPath: path).standardizedFileURL
        guard url.path.hasPrefix(base) else { return url.lastPathComponent }
        let inside = url.path.dropFirst(base.count).split(separator: "/")
        return (["Prism"] + inside.map(String.init)).joined(separator: " › ")
    }

    static let downloads = FolderTree(root: Folders.downloads)
}

/// Picking one of the folders, or a new one.
struct FolderPanel: View {
    let title: String
    /// The folder in use, as a path.
    let now: String?
    let button: String
    /// Only another folder than `now` makes sense: something is moved.
    let elsewhere: Bool
    /// True closes the panel.
    let pick: (String) async -> Bool

    @State private var folders: [FolderTree.Folder] = []
    @State private var chosen: String
    @State private var name = ""
    @State private var naming = false
    @State private var problem: Problem?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    init(title: String, now: String?, button: String = t("Choose"), elsewhere: Bool = false, pick: @escaping (String) async -> Bool) {
        self.title = title
        self.now = now
        self.button = button
        self.elsewhere = elsewhere
        self.pick = pick
        _chosen = State(initialValue: now ?? Folders.downloads.path)
    }

    var body: some View {
        ScrollViewReader { scroll in panel.task { await read(); show(scroll) } }
    }

    /// The folder in use can be far down.
    private func show(_ scroll: ScrollViewProxy) {
        guard let on = folders.first(where: { same($0.url.path, chosen) }) else { return }
        Task {
            // Its row isn't there yet.
            try? await Task.sleep(for: .milliseconds(60))
            scroll.scrollTo(on.id, anchor: .center)
        }
    }

    private var panel: some View {
        Panel(title, height: .half, keep: !name.isEmpty) {
            if naming {
                Field(t("Folder name"), text: $name, icon: "folder", problem: problem.map { t($0.text) }) { Task { await make() } }
                    .onChange(of: name) { problem = nil }
                ActionButton(t("Create folder"), icon: "plus", kind: .secondary, small: true) { await make() }.disabled(name.isEmpty)
            } else {
                ActionButton(t("New folder"), icon: "plus", kind: .ghost, small: true) { naming = true }
            }
            LazyVStack(spacing: 0) {
                row("Prism", path: Folders.downloads.path, depth: 0)
                ForEach(folders) { row($0.name, path: $0.url.path, depth: $0.depth + 1) }
            }
        } footer: {
            ActionButton(button, wide: true) { if await pick(chosen) { dismiss.forSure() } }
                // It is there already.
                .disabled(elsewhere && now.map { same($0, chosen) } == true)
                .accessibilityIdentifier("folder.pick")
        }
    }

    private func read() async { folders = await Task.detached(priority: .userInitiated) { FolderTree.downloads.read() }.value }

    private func make() async {
        let (name, at) = (name, URL(fileURLWithPath: chosen))
        do {
            let new = try await Task.detached(priority: .userInitiated) { try FolderTree.downloads.make(name, in: at) }.value
            await read()
            chosen = new.path
            self.name = ""
            naming = false
        } catch {
            problem = Problem(error)
        }
    }

    private func row(_ name: String, path: String, depth: Int) -> some View {
        let on = same(path, chosen)
        return Button { chosen = path } label: {
            HStack(spacing: 12) {
                Icon(on ? "folder-open" : "folder", size: 22).foregroundStyle(on ? theme.accent : theme.text2)
                Text(name).type(on ? .strong : .body).lineLimit(2).truncationMode(.middle).frame(maxWidth: .infinity, alignment: .leading)
                if on { Icon("check", size: 20).foregroundStyle(theme.accent) }
            }
            .padding(.leading, CGFloat(depth) * 20)
            .frame(minHeight: 50)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement()
        .accessibilityLabel(name)
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }

    private func same(_ a: String, _ b: String) -> Bool { URL(fileURLWithPath: a).standardizedFileURL.path == URL(fileURLWithPath: b).standardizedFileURL.path }
}

struct MovePanel: View {
    let items: [Item]
    let done: () -> Void
    @Environment(Actions.self) private var actions

    var body: some View {
        let used = Set(items.map(\.saveDir))
        // What failed because of its folder goes on from the new one.
        let again = items.filter { $0.status == .failed && $0.fix == .chooseFolder }.map(\.id)
        FolderPanel(title: t("Move to folder"), now: used.count == 1 ? used.first : nil, button: t("Move here"), elsewhere: true) { dir in
            guard await actions.move(items.map(\.id), to: dir) else { return false }
            if !again.isEmpty { await actions.start(again) }
            done()
            return true
        }
    }
}
