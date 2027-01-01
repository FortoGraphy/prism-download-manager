import PrismCore
import PrismShared
import SwiftUI

/// "…" of a download, the same everywhere: at most six lines, the first one is its detail. What is
/// needed less often is one step further, or in the detail under "More details".
struct ItemMenu: View {
    let item: Item
    let missing: Bool
    /// False in the detail itself.
    var detail = true
    let job: (ItemJob.Kind, [Item]) -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions

    var body: some View {
        let here = item.status == .completed && !missing
        if detail { MenuItem(t("Details"), icon: "info") { nav.show(item: item.id) } }
        if item.trashed {
            MenuItem(t("Restore"), icon: "restore") { Task { await actions.restore([item.id]) } }
        } else if here {
            ShareLink(item: item.file) { Label { Text(t("Share")) } icon: { Image(glyph: "share-up") } }
            MenuItem("Prism Send", icon: "send") { actions.send(item, nav: nav) }
        } else if missing, item.hasAddress {
            MenuItem(t("Download again"), icon: "download-again") { Task { await actions.again([item.id]) } }
        } else {
            let action = item.mainAction
            MenuItem(action.title, icon: action.icon) { Task { await actions.main(item) } }
            if item.hasAddress { MenuItem(t("Copy link"), icon: "copy") { actions.copy(item.pageURL, saying: t("Link copied")) } }
        }
        if !item.trashed { Menu { more(here) } label: { Label { Text(t("More (menu)")) } icon: { Image(glyph: "more") } } }
        // What takes it away is the last thing in a menu.
        RemoveItems(items: [item], files: here, job: job)
    }

    @ViewBuilder private func more(_ here: Bool) -> some View {
        if here {
            FileChanges(item: item, job: job)
            if item.kind != .torrent { MenuItem(t("Move to folder"), icon: "folder") { job(.move, [item]) } }
        }
        if item.kind != .torrent, !missing { MenuItem(t("Rename"), icon: "rename") { job(.rename, [item]) } }
        MenuItem(t("Move to category"), icon: "tag") { job(.category, [item]) }
        if item.status != .completed { MenuItem(t("Move to queue"), icon: "queue") { job(.queue, [item]) } }
        if let page = item.page { MenuItem(t("Open the page"), icon: "globe") { nav.openPage(page) } }
    }
}

/// The lines of a menu that take downloads away. `files`: they have files that can stay or go.
struct RemoveItems: View {
    let items: [Item]
    let files: Bool
    var gone: () -> Void = {}
    let job: (ItemJob.Kind, [Item]) -> Void
    @Environment(Actions.self) private var actions

    var body: some View {
        if items.contains(where: \.trashed) {
            MenuItem(t("Delete permanently"), icon: "delete", role: .destructive) { job(.delete, items) }
        } else if files {
            MenuItem(t("Remove from the list"), icon: "close") { away(files: false) }
            MenuItem(t("Delete with files"), icon: "delete", role: .destructive) { away(files: true) }
        } else {
            MenuItem(t("Delete"), icon: "delete", role: .destructive) { away(files: false) }
        }
    }

    private func away(files: Bool) {
        Task {
            await actions.remove(items, files: files) { job($0, $1) }
            gone()
        }
    }
}

/// What can be made of a finished file.
struct FileChanges: View {
    let item: Item
    let job: (ItemJob.Kind, [Item]) -> Void
    @Environment(Actions.self) private var actions

    var body: some View {
        if PhotoSaver.takes(item) { MenuItem(t("Save in Photos"), icon: "file-image") { Task { await actions.photos(item) } } }
        if item.extractable, item.archive?.state != .extracting {
            MenuItem(t("Extract here"), icon: "file-archive") { Task { await actions.extract(item) { job($0, $1) } } }
        }
        if ["type-video", "type-audio", "type-image"].contains(item.tint) {
            MenuItem(t("Convert to…"), icon: "convert") { job(.convert, [item]) }
            MenuItem(t("Make smaller"), icon: "shrink") { job(.shrink, [item]) }
        }
    }
}

extension Actions {
    /// One finished download to another device.
    func send(_ item: Item, nav: Navigation) {
        guard let file = LibraryFile(at: item.path) else { return }
        send([file], nav: nav)
    }

    func photos(_ item: Item) async {
        do {
            try await PhotoSaver.save(item.file, video: item.tint == "type-video")
            notices.say(t("Saved to Photos"), icon: "check")
        } catch {
            notices.fail(error)
        }
    }
}
