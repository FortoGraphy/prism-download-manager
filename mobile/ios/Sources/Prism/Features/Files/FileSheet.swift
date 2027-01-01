import PrismCore
import PrismShared
import SwiftUI

/// One or more files and what can be done with them.
struct FileSheet: View {
    let files: [LibraryFile]
    let next: (FileJob?) -> Void
    let leave: () -> Void
    var gone: ([String: String?]) -> Void = { _ in }
    @State private var more = false
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        let acts = FileAct.of(files, extractable: files.first.map { f in f.itemId.flatMap { store.item($0) }?.extractable ?? (f.kind == .archive && !f.isFolder) } ?? false)
        Panel(files.count == 1 ? "" : t("{count} selected", ["count": files.count])) {
            VStack(alignment: .leading, spacing: 0) {
                if files.count == 1, let f = files.first { head(f) }
                let first = FileAct.first(acts)
                let list = more ? acts : first
                ForEach(Array(list.enumerated()), id: \.element) { n, a in
                    if n > 0 { Hairline().padding(.leading, 38) }
                    if a == .share {
                        ShareLink(items: files.map { URL(fileURLWithPath: $0.path) }) { face(a) }.buttonStyle(PressStyle(scale: 0.99)).accessibilityIdentifier("file.share")
                    } else {
                        OnceButton { await run(a) } label: { busy in face(a, busy) }.accessibilityIdentifier("file.\(a)")
                    }
                }
                if !more, first.count < acts.count {
                    Hairline().padding(.leading, 38)
                    Button { more = true } label: {
                        HStack(spacing: 16) {
                            Icon("more", size: 22).foregroundStyle(theme.text2)
                            Text(t("More")).type(.body).fontWeight(.medium).foregroundStyle(theme.text)
                            Spacer(minLength: 0)
                            Icon("chevron-down", size: 18).foregroundStyle(theme.text3)
                        }
                        .frame(minHeight: 52)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(PressStyle(scale: 0.99))
                    .accessibilityIdentifier("file.more")
                }
            }
        }
    }

    private func head(_ f: LibraryFile) -> some View {
        HStack(spacing: 14) {
            FileThumb(file: f, width: f.kind == .video ? 104 : 60, height: 60, radius: 14)
            VStack(alignment: .leading, spacing: 3) {
                Text(f.shown).type(.strong).lineLimit(3).truncationMode(.middle)
                Text(Format.line(Format.bytes(f.size), Format.date(f.changedAt))).type(.caption, digits: true).foregroundStyle(theme.text2)
                Text(FolderTree.downloads.title((f.path as NSString).deletingLastPathComponent)).type(.caption).foregroundStyle(theme.text3).lineLimit(1).truncationMode(.middle)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .combine)
        .padding(.top, -34)
        .padding(.trailing, 40)
        .padding(.bottom, 14)
    }

    private func face(_ a: FileAct, _ busy: Bool = false) -> some View {
        HStack(spacing: 16) {
            Icon(a.icon, size: 22).foregroundStyle(a == .delete ? theme.danger : theme.text2)
            Text(a.title).type(.body).fontWeight(.medium).foregroundStyle(a == .delete ? theme.danger : theme.text)
            Spacer(minLength: 0)
            // A large archive takes its time.
            if busy { ProgressView() }
        }
        .frame(minHeight: 52)
        .contentShape(Rectangle())
    }

    private func run(_ a: FileAct) async {
        switch a {
        case .share: break
        case .send:
            dismiss.forSure()
            leave()
            actions.send(files, nav: nav)
        case .photos:
            await actions.savePhotos(files)
            dismiss.forSure()
        case .zip:
            dismiss.forSure()
            await actions.zip(files)
        case .extract:
            guard let f = files.first else { return }
            let problem = await actions.extract(path: f.path)
            if problem?.fix == .archivePassword { return next(FileJob(.password, files)) }
            dismiss.forSure()
            if let problem { actions.notices.fail(problem) }
        case .download:
            if let id = files.first?.itemId {
                dismiss.forSure()
                leave()
                nav.uncover()
                nav.show(item: id)
            }
        case .convert: next(FileJob(.convert, files))
        case .shrink: next(FileJob(.shrink, files))
        case .rename: next(FileJob(.rename, files))
        case .move: next(FileJob(.move, files))
        case .delete:
            // At once, with a way back. The menu goes first, the page with the file under it only then.
            dismiss.forSure()
            try? await Task.sleep(for: .milliseconds(320))
            gone(.gone(files.map(\.path)))
            actions.delete(files: files)
        }
    }
}
