import ImageIO
import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// Pictures over the whole screen: swiping goes to the next one, two fingers make it bigger, down
/// closes it.
struct PictureScreen: View {
    let path: String
    @State private var list: [LibraryFile] = []
    @State private var at: String?
    /// The places of the pictures deleted here, while they can come back.
    @State private var taken: [String: Int] = [:]
    @State private var bars = true
    @State private var big = false
    @State private var pull: CGFloat = 0
    @GestureState private var down = false
    @State private var job: FileJob?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme

    init(path: String) {
        self.path = path
        let near = Shelf.shared.near(path, kind: .picture)
        _list = State(initialValue: near.isEmpty ? [LibraryFile(at: path)].compactMap { $0 } : near)
        _at = State(initialValue: path)
    }

    private var now: LibraryFile? { list.first { $0.path == at } }

    var body: some View {
        ZStack {
            Color.black.opacity(1 - min(0.6, Double(abs(pull)) / 500)).ignoresSafeArea()
            GeometryReader { g in
                ScrollView(.horizontal, showsIndicators: false) {
                    LazyHStack(spacing: 0) {
                        ForEach(list) { f in
                            PicturePage(file: f, near: f.path == at) { withAnimation(.easeOut(duration: 0.18)) { bars.toggle() } } zoomed: { if f.path == at { big = $0 } }
                                .frame(width: g.size.width, height: g.size.height)
                                .id(f.path)
                        }
                    }
                    .scrollTargetLayout()
                }
                .scrollTargetBehavior(.paging)
                .scrollPosition(id: $at)
                .scrollDisabled(big)
            }
            .ignoresSafeArea()
            .offset(y: pull)
            .simultaneousGesture(close)
            if bars { chrome.transition(.opacity) }
        }
        .environment(\.colorScheme, .dark)
        .environment(\.theme, theme.night)
        .statusBarHidden(!bars)
        .onChange(of: at) { big = false }
        .settles(down) { if pull != 0 { withAnimation(Moves.change(calm)) { pull = 0 } } }
        .onChange(of: FileBin.shared.back.map(\.path)) { back(FileBin.shared.back) }
        .fileJobs($job, tells: true, leave: { dismiss() }, gone: gone)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pictures")
    }

    private var close: some Gesture {
        DragGesture(minimumDistance: 24)
            .updating($down) { _, down, _ in down = true }
            .onChanged { v in if !big, abs(v.translation.height) > abs(v.translation.width) * 1.4 || pull != 0 { pull = max(0, v.translation.height) } }
            .onEnded { v in
                if !big, pull > 110 || pull > 30 && v.predictedEndTranslation.height > 380 { return dismiss() }
                withAnimation(Moves.change(calm)) { pull = 0 }
            }
    }

    private var chrome: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                IconButton("chevron-left", t("Back"), kind: .bare, size: 24) { dismiss() }
                VStack(alignment: .leading, spacing: 1) {
                    Text(now?.shown ?? "").type(.strong).lineLimit(1).truncationMode(.middle)
                    if let now {
                        let n = (list.firstIndex { $0.path == now.path } ?? 0) + 1
                        Text(Format.line(list.count > 1 ? t("{n} of {count}", ["n": n, "count": list.count]) : nil, Format.bytes(now.size))).type(.caption, digits: true).opacity(0.75)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
                if let now {
                    ShareLink(item: URL(fileURLWithPath: now.path)) { IconPlate(icon: "share-up", kind: .bare) }.accessibilityLabel(t("Share"))
                    IconButton("more", t("Options: {name}", ["name": now.shown]), kind: .bare) { job = FileJob(.menu, [now]) }
                }
            }
            .foregroundStyle(.white)
            .padding(.horizontal, 8).padding(.vertical, 6)
            .background(alignment: .top) {
                LinearGradient(colors: [.black.opacity(0.7), .clear], startPoint: .top, endPoint: .bottom).padding(.bottom, -24).ignoresSafeArea().allowsHitTesting(false)
            }
            Spacer(minLength: 0)
        }
    }

    /// A deleted picture goes and the next one comes; a renamed one stays.
    private func gone(_ paths: [String: String?]) {
        for (old, new) in paths {
            guard let n = list.firstIndex(where: { $0.path == old }) else { continue }
            if let new {
                guard let f = LibraryFile(at: new) else { continue }
                list[n] = f
                if at == old { at = new }
            } else {
                list.remove(at: n)
                taken[old] = n
                if at == old { at = list[safe: min(n, list.count - 1)]?.path }
            }
        }
        if list.isEmpty { dismiss() }
    }

    /// Undo: the picture is in its place again, and on the screen.
    private func back(_ files: [LibraryFile]) {
        let mine = files.filter { taken[$0.path] != nil }
        guard let first = mine.first else { return }
        list = Self.with(mine, at: taken, list)
        taken = [:]
        at = first.path
    }

    static func with(_ files: [LibraryFile], at places: [String: Int], _ list: [LibraryFile]) -> [LibraryFile] {
        var list = list
        for f in files.sorted(by: { places[$0.path] ?? 0 < places[$1.path] ?? 0 }) where !list.contains(where: { $0.path == f.path }) {
            list.insert(f, at: min(places[f.path] ?? 0, list.count))
        }
        return list
    }
}

/// One picture. It is read when it comes near, as big as the screen can use.
private struct PicturePage: View {
    let file: LibraryFile
    let near: Bool
    let tap: () -> Void
    let zoomed: (Bool) -> Void
    @State private var image: UIImage?
    @State private var bad = false

    var body: some View {
        ZStack {
            if let image {
                Zoom(image: image, tap: tap, zoomed: zoomed)
                    .accessibilityElement().accessibilityLabel(file.shown).accessibilityAddTraits(.isImage)
            } else if bad {
                VStack(spacing: 12) {
                    Icon("images", size: 40, grows: false).opacity(0.6)
                    Text(t("This picture can't be shown. It may be damaged.")).type(.body).multilineTextAlignment(.center)
                }
                .foregroundStyle(.white).padding(32)
                .frame(maxWidth: .infinity, maxHeight: .infinity).contentShape(Rectangle()).onTapGesture(perform: tap)
            } else {
                if let small = Previews.shared.known(file.path, changed: file.changedAt, side: 500) { Image(uiImage: small).resizable().scaledToFit() }
                ProgressView().tint(.white)
            }
        }
        .task(id: file.path) {
            let path = file.path
            let made = await Task.detached(priority: .userInitiated) { Previews.photo(CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil), 3200).map { UIImage(cgImage: $0) } }.value
            guard !Task.isCancelled else { return }
            image = made
            bad = made == nil
        }
        .onDisappear { image = nil }
    }
}

/// The system's own zooming, with the feel everybody knows.
private struct Zoom: UIViewRepresentable {
    let image: UIImage
    let tap: () -> Void
    let zoomed: (Bool) -> Void

    func makeCoordinator() -> Hand { Hand(self) }

    func makeUIView(context: Context) -> Holder {
        let view = Holder()
        view.delegate = context.coordinator
        view.picture.image = image
        let hand = context.coordinator
        let twice = UITapGestureRecognizer(target: hand, action: #selector(Hand.twice))
        twice.numberOfTapsRequired = 2
        let once = UITapGestureRecognizer(target: hand, action: #selector(Hand.once))
        once.require(toFail: twice)
        view.addGestureRecognizer(twice)
        view.addGestureRecognizer(once)
        return view
    }

    func updateUIView(_ view: Holder, context: Context) {
        context.coordinator.zoom = self
        if view.picture.image !== image { view.picture.image = image; view.fitted = .zero; view.setNeedsLayout() }
    }

    final class Hand: NSObject, UIScrollViewDelegate {
        var zoom: Zoom
        init(_ zoom: Zoom) { self.zoom = zoom }

        func viewForZooming(in view: UIScrollView) -> UIView? { (view as? Holder)?.picture }

        func scrollViewDidZoom(_ view: UIScrollView) {
            (view as? Holder)?.center()
            view.isScrollEnabled = view.zoomScale > view.minimumZoomScale * 1.01
        }

        func scrollViewDidEndZooming(_ view: UIScrollView, with _: UIView?, atScale _: CGFloat) { zoom.zoomed(view.zoomScale > view.minimumZoomScale * 1.01) }

        @objc func once() { zoom.tap() }

        @objc func twice(_ r: UITapGestureRecognizer) {
            guard let view = r.view as? Holder else { return }
            if view.zoomScale > view.minimumZoomScale * 1.01 {
                view.setZoomScale(view.minimumZoomScale, animated: true)
                zoom.zoomed(false)
            } else {
                let at = r.location(in: view.picture), scale = max(view.minimumZoomScale * 2.5, min(1, view.maximumZoomScale))
                let size = CGSize(width: view.bounds.width / scale, height: view.bounds.height / scale)
                view.zoom(to: CGRect(x: at.x - size.width / 2, y: at.y - size.height / 2, width: size.width, height: size.height), animated: true)
                zoom.zoomed(true)
            }
        }
    }

    final class Holder: UIScrollView {
        let picture = UIImageView()
        var fitted = CGSize.zero

        init() {
            super.init(frame: .zero)
            showsHorizontalScrollIndicator = false
            showsVerticalScrollIndicator = false
            contentInsetAdjustmentBehavior = .never
            isScrollEnabled = false
            backgroundColor = .clear
            addSubview(picture)
        }

        @available(*, unavailable)
        required init?(coder _: NSCoder) { nil }

        override func layoutSubviews() {
            super.layoutSubviews()
            guard let size = picture.image?.size, size.width > 0, size.height > 0, bounds.width > 0 else { return }
            if fitted != bounds.size {
                fitted = bounds.size
                zoomScale = 1
                picture.frame = CGRect(origin: .zero, size: size)
                contentSize = size
                let fit = min(bounds.width / size.width, bounds.height / size.height)
                minimumZoomScale = fit
                maximumZoomScale = max(fit * 6, 2)
                zoomScale = fit
            }
            center()
        }

        /// A picture smaller than the screen stands in its middle.
        func center() {
            let size = picture.frame.size
            picture.center = CGPoint(x: max(size.width, bounds.width) / 2, y: max(size.height, bounds.height) / 2)
        }
    }
}
