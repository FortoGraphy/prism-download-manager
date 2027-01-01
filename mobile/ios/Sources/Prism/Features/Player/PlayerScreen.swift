import AVKit
import PrismCore
import PrismShared
import QuickLook
import SwiftUI
import UIKit

/// Whatever file the app opens: films and songs in the player, pictures in the viewer, the rest
/// with what the system can show. `id`: the ID of a download, or the path of a file.
struct PlayerScreen: View {
    let id: String
    /// The picture this was opened for. The viewer goes on to others, so what happens to this one is its business.
    @State private var picture: String?
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room

    private var path: String { picture ?? (id.hasPrefix("/") ? id : store.item(id)?.path ?? "") }

    var body: some View {
        // Something that plays from the web has no file; the file may also be gone by now.
        let playing = Player.shared.media?.id == id
        if TubeDesk.shared.has(id) || playing && path.isEmpty {
            WatchPage()
        } else if playing || picture != nil || FileManager.default.fileExists(atPath: path) {
            switch picture == nil ? FileKind(path: path) : .picture {
            case .video, .music: PlayerPage(path: path)
            case .picture: PictureScreen(path: path).onAppear { picture = path }
            case .folder: FolderScreen(path: path)
            default: Preview(url: URL(fileURLWithPath: path)) { nav.leave() }.ignoresSafeArea(edges: .top).padding(.bottom, room.bar)
            }
        } else {
            ZStack {
                Backdrop().underBars()
                VStack(spacing: 0) {
                    PageBar(title: "", back: { nav.leave() }) {}
                    EmptyState(t("The file is no longer there."), button: (t("Back"), nil, { nav.leave() })).frame(maxHeight: .infinity)
                }
                .padding(.bottom, room.bar)
            }
        }
    }
}

/// What the system can show: documents, texts, tables.
struct Preview: UIViewControllerRepresentable {
    let url: URL
    let close: () -> Void

    func makeCoordinator() -> Source { Source(url: url, close: close) }

    func makeUIViewController(context: Context) -> UINavigationController {
        let view = QLPreviewController()
        view.dataSource = context.coordinator
        // The same arrow at the same place as on every other screen.
        let back = UIBarButtonItem(image: UIImage(systemName: "chevron.backward"), style: .plain, target: context.coordinator, action: #selector(Source.done))
        back.accessibilityLabel = t("Back")
        view.navigationItem.leftBarButtonItem = back
        return UINavigationController(rootViewController: view)
    }

    func updateUIViewController(_: UINavigationController, context _: Context) {}

    final class Source: NSObject, QLPreviewControllerDataSource {
        let url: URL
        let close: () -> Void

        init(url: URL, close: @escaping () -> Void) {
            self.url = url
            self.close = close
        }

        func numberOfPreviewItems(in _: QLPreviewController) -> Int { 1 }
        func previewController(_: QLPreviewController, previewItemAt _: Int) -> any QLPreviewItem { url as NSURL }
        @objc func done() { close() }
    }
}

/// The line at the top of a page with the player: back at the left as everywhere, where the user is,
/// and at most a few buttons. Going back leaves it playing in the small player; its cross ends it.
struct PageBar<Trailing: View>: View {
    let title: String
    let back: () -> Void
    @ViewBuilder let trailing: Trailing

    var body: some View {
        ZStack {
            Text(title).type(.strong, most: 1.4).lineLimit(1).padding(.horizontal, 104).accessibilityAddTraits(.isHeader)
            HStack(spacing: 4) {
                IconButton("chevron-left", t("Back")) { back() }.accessibilityIdentifier("back")
                Spacer(minLength: 0)
                trailing
            }
        }
        .padding(.horizontal, 14)
        .frame(height: 56)
    }
}

/// The page of a film or a song from the phone.
struct PlayerPage: View {
    let path: String
    private let player = Player.shared
    @State private var job: FileJob?
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    var body: some View {
        SwiftUI.Group {
            if player.media == nil {
                Backdrop().underBars()
            } else if player.hasPicture {
                ZStack {
                    Backdrop().underBars()
                    PlayerStage(player: player, leave: { nav.leave() }) { bar } below: { below }
                }
            } else {
                MusicPage(player: player, leave: { nav.leave() }) { bar }
            }
        }
        .task(id: path) { start() }
        .fileJobs($job, tells: true, leave: { nav.leave() }) { gone in
            // The file that plays has another name now, or is gone.
            if gone[path] == .some(nil) { nav.leave() }
        }
    }

    private func start() {
        guard player.media?.id != path || player.state == .empty else { return }
        let shelf = Shelf.shared
        let kind = FileKind(name: path)
        let around = shelf.near(path, kind: kind)
        let list = around.isEmpty ? [PlayerMedia(path: path, title: store.items.first { $0.path == path }?.media?.title)] : around.map(PlayerMedia.init)
        player.open(list, at: list.firstIndex { $0.id == path } ?? 0, continues: kind == .music)
        if shelf.files == nil {
            // Opened from the downloads before anybody looked at the files: the others come later.
            Task {
                await shelf.read(store)
                let near = shelf.near(path, kind: kind)
                if near.count > 1, player.queue.count == 1, player.media?.id == path { player.replace(queue: near.map(PlayerMedia.init)) }
            }
        }
    }

    private var bar: some View {
        PageBar(title: t("Now playing"), back: { nav.leave() }) {
            RouteButton()
            IconButton("more", t("Options: {name}", ["name": player.media?.title ?? ""])) {
                if let f = player.media?.path.flatMap({ Shelf.shared.file($0) ?? LibraryFile(at: $0) }) { job = FileJob(.menu, [f]) }
            }
            .accessibilityIdentifier("player.file")
        }
    }

    private var below: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(player.media?.title ?? "").type(.title2).lineLimit(3)
                    if let detail = player.media?.detail { Text(detail).type(.label, digits: true).foregroundStyle(theme.text2) }
                }
                .accessibilityElement(children: .combine)
                .padding(.vertical, 14)
                if player.queue.count > 1 {
                    SectionHeader(t("More on this device"))
                    ForEach(Array(player.queue.enumerated()), id: \.element.id) { n, m in
                        if n != player.place { QueueRow(media: m) { player.go(to: n) } }
                    }
                }
            }
            .padding(.horizontal, 20)
        }
        .barSpace()
    }
}

/// Another video or song of the list.
struct QueueRow: View {
    let media: PlayerMedia
    var on = false
    let open: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: open) {
            HStack(spacing: 14) {
                SwiftUI.Group {
                    if let file = media.file { FileThumb(file: file, width: media.music ? 48 : 120, height: media.music ? 48 : 68, radius: 13) } else {
                        Poster(media: media, fits: false).frame(width: media.music ? 48 : 120, height: media.music ? 48 : 68).clipShape(RoundedRectangle(cornerRadius: 13, style: .continuous))
                    }
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text(media.title).type(.strong).lineLimit(2).foregroundStyle(on ? theme.accent : theme.text)
                    if let detail = media.detail { Text(detail).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(1) }
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                if on { Icon("sound", size: 20).foregroundStyle(theme.accent) }
            }
            .padding(.vertical, 6)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement()
        .accessibilityLabel(Format.line(media.title, media.detail))
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }
}

/// Another screen or speaker (AirPlay).
struct RouteButton: View {
    @Environment(\.theme) private var theme

    var body: some View {
        #if !ISIM
        Picker(color: UIColor(theme.text)).frame(width: 44, height: 44).glassCapsule(.control)
        #endif
    }

    private struct Picker: UIViewRepresentable {
        let color: UIColor
        func makeUIView(context _: Context) -> AVRoutePickerView {
            let view = AVRoutePickerView()
            view.prioritizesVideoDevices = true
            return view
        }

        func updateUIView(_ view: AVRoutePickerView, context _: Context) {
            view.tintColor = color
            view.activeTintColor = color
        }
    }
}

// ----- a file as something to play

extension PlayerMedia {
    init(_ f: LibraryFile) {
        self.init(
            id: f.path, title: f.shown, detail: f.duration.map { Format.clock($0) }, picture: f.thumbnail, music: f.kind == .music, source: .file(f.path)
        )
        file = f
    }

    /// `title`: of a video from the list, which is called by it there.
    init(path: String, title: String? = nil) {
        let known = title.flatMap { $0.isEmpty ? nil : $0 }
        self.init(id: path, title: known ?? (path as NSString).lastPathComponent, music: FileKind(name: path) == .music, source: .file(path))
    }
}
