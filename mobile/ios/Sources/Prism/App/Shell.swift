import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// How much room the window gives. Only its size decides, never the kind of device: an iPad app
/// in a narrow window is a phone.
struct Room: Equatable {
    enum Kind {
        /// Under 600: one column, bar at the bottom.
        case narrow
        /// 600–839: a rail with icons, one column with wider margins.
        case medium
        /// From 840: a rail with names, two columns.
        case wide
    }

    var size = CGSize(width: 390, height: 844)
    /// What the bottom bar covers. `Screen` and `.barSpace()` leave it free.
    var bar: CGFloat = 0

    var kind: Kind { size.width < 600 || low ? .narrow : size.width < 840 ? .medium : .wide }
    /// A phone on its side: the prism stands at the left, the list at the right.
    var low: Bool { size.height < 480 && size.width > size.height }
    var margin: CGFloat { kind == .narrow ? 20 : 28 }
    /// The rail at the left, inside of the shell; the background goes on under it.
    var rail: CGFloat = 0
    /// How wide what is picked stands beside its list (`Columns`).
    var detail: CGFloat { kind == .wide ? min(420, max(320, (size.width - 220) * 0.42)) : 0 }
}

private struct RoomKey: EnvironmentKey {
    static let defaultValue = Room()
}

extension EnvironmentValues {
    var room: Room {
        get { self[RoomKey.self] }
        set { self[RoomKey.self] = newValue }
    }
}

extension View {
    /// For a list or scroll view of your own: its last row can be scrolled out from under the bar.
    func barSpace() -> some View { modifier(BarSpace()) }
}

private struct BarSpace: ViewModifier {
    @Environment(\.room) private var room
    func body(content: Content) -> some View { content.contentMargins(.bottom, room.bar + 24, for: .scrollContent) }
}

private struct FoldKey: EnvironmentKey {
    static let defaultValue = 0.0
}

extension EnvironmentValues {
    /// 0: the content under the header is at its beginning, 1: it has gone under it.
    var headerFold: Double {
        get { self[FoldKey.self] }
        set { self[FoldKey.self] = newValue }
    }
}

extension View {
    /// The header of a list or scroll view of your own: it stays, the content goes under it.
    func pinnedHeader(@ViewBuilder _ header: () -> some View) -> some View { modifier(PinnedHeader(width: nil, header: header())) }

    /// Buttons that stay at the bottom of a page, over the app's bar; the content goes under them.
    func floatingFooter(@ViewBuilder _ footer: () -> some View) -> some View { modifier(FloatingFooter(footer: footer())) }

    /// How far the content has gone up: 0 or less at its beginning. Older systems than iOS 18 say nothing.
    @ViewBuilder func onScrolled(_ tell: @escaping (CGFloat) -> Void) -> some View {
        if #available(iOS 18, *) {
            onScrollGeometryChange(for: CGFloat.self) { ($0.contentOffset.y + $0.contentInsets.top).rounded() } action: { _, y in tell(y) }
        } else {
            self
        }
    }
}

private struct PinnedHeader<Header: View>: ViewModifier {
    let width: CGFloat?
    let header: Header
    @State private var fold = 0.0
    /// As high as a header with one line and buttons, until it is measured.
    @State private var high: CGFloat = 60
    @Environment(\.room) private var room
    @Environment(\.calm) private var calm

    /// A pushed page: its name is in the system's bar.
    private var nothing: Bool {
        if Header.self == EmptyView.self { return true }
        let m = Mirror(reflecting: header)
        return m.displayStyle == .optional && m.children.isEmpty
    }

    func body(content: Content) -> some View {
        if nothing {
            content
        } else {
            // Over the content, which really goes under it; so the glass has something to show.
            content
                .contentMargins(.top, high, for: .scrollContent)
                .onScrolled { y in
                    // In twelve steps: the header is drawn again only while its name shrinks.
                    let now = (min(1, max(0, y / 44)) * 12).rounded() / 12
                    if now != fold { fold = calm ? (now > 0.5 ? 1 : 0) : now }
                }
                .overlay(alignment: .top) {
                    IfAny(insets: EdgeInsets(top: 6, leading: room.margin, bottom: 10, trailing: room.margin)) { header }
                        .frame(maxWidth: width.map { $0 + 2 * room.margin }, alignment: .leading)
                        .frame(maxWidth: .infinity)
                        .environment(\.headerFold, fold)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { high = $0 }
                        .background {
                            EdgeVeil(edge: .top, solid: 0.86).padding(.bottom, -20).toEdge(.top).opacity(min(1, fold * 2))
                        }
                }
        }
    }
}

/// Margins around a view that may be nothing at all; then there are none.
private struct IfAny: Layout {
    let insets: EdgeInsets

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let one = subviews.first else { return .zero }
        let size = one.sizeThatFits(inside(proposal))
        if size.height == 0 { return .zero }
        return CGSize(width: proposal.width ?? size.width + insets.leading + insets.trailing, height: size.height + insets.top + insets.bottom)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let size = ProposedViewSize(width: bounds.width - insets.leading - insets.trailing, height: max(0, bounds.height - insets.top - insets.bottom))
        for s in subviews { s.place(at: CGPoint(x: bounds.minX + insets.leading, y: bounds.minY + insets.top), proposal: size) }
    }

    private func inside(_ p: ProposedViewSize) -> ProposedViewSize {
        ProposedViewSize(width: p.width.map { max(0, $0 - insets.leading - insets.trailing) }, height: p.height.map { max(0, $0 - insets.top - insets.bottom) })
    }
}

private struct FloatingFooter<Footer: View>: ViewModifier {
    let footer: Footer
    @State private var high: CGFloat = 70
    @Environment(\.room) private var room

    func body(content: Content) -> some View {
        content
            // `.barSpace()` inside leaves the footer free as it does the app's bar.
            .transformEnvironment(\.room) { $0.bar = high }
            .overlay(alignment: .bottom) {
                footer
                    .padding(.horizontal, room.margin)
                    .padding(.vertical, 10)
                    .frame(maxWidth: 760)
                    .frame(maxWidth: .infinity)
                    .padding(.bottom, room.bar)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { high = $0 }
                    .background { EdgeVeil(edge: .bottom, solid: 0.4).padding(.top, -20).toEdge(.bottom) }
            }
    }
}

/// A page: content that scrolls under the bars and, on the first screen of a tab, a header that
/// stays above it.
struct Screen<Header: View, Content: View>: View {
    /// Content is never wider than this; nil = as wide as the window.
    var width: CGFloat? = 760
    @ViewBuilder let header: Header
    @ViewBuilder let content: Content
    @Environment(\.room) private var room

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) { content }
                .measured()
                .padding(.horizontal, room.margin)
                .padding(.top, 6)
                .frame(maxWidth: width.map { $0 + 2 * room.margin }, alignment: .leading)
                .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .barSpace()
        .modifier(PinnedHeader(width: width, header: header))
    }
}

/// The header of a page over another one, everywhere the same: the way back, its name and at most two
/// buttons. The page itself hides the system's bar (`.ownHeader()`).
struct PageHeader<Trailing: View>: View {
    let title: String
    @ViewBuilder let trailing: Trailing
    @Environment(\.dismiss) private var dismiss

    init(_ title: String, @ViewBuilder trailing: () -> Trailing) {
        self.title = title
        self.trailing = trailing()
    }

    var body: some View { ScreenHeader(title, back: { dismiss() }, small: true) { trailing } }
}

extension PageHeader where Trailing == EmptyView {
    init(_ title: String) { self.init(title) { EmptyView() } }
}

extension View {
    /// A pushed page with a `PageHeader`: without the system's bar, and the swipe from the edge still
    /// goes back.
    func ownHeader() -> some View { toolbar(.hidden, for: .navigationBar).background { SwipeBack() } }
}

struct Shell: View {
    @Environment(Navigation.self) private var nav
    @Environment(PrismStore.self) private var store
    @Environment(Notices.self) private var notices
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    /// Tabs that were opened stay alive, so a page in the browser or a place in a list isn't lost.
    @State private var opened: Set<Navigation.Tab> = []

    var body: some View {
        @Bindable var nav = nav
        // Read here, not only in the closure: that alone wouldn't draw this view again.
        let _ = (nav.sheet, nav.cover, nav.paper, nav.picked)
        let overPage = nav.paper && nav.tab == .browser && nav.page == nil
        GeometryReader { g in
            let room = room(g)
            HStack(spacing: 0) {
                if room.kind != .narrow, !film(room) { Color.clear.frame(width: room.rail) }
                ZStack {
                    tabs(room)
                    // The page of a video, a song or a document. Not a cover of the system: the bar
                    // with the ways to everywhere else stays.
                    if let page = nav.page {
                        PlayerScreen(id: page)
                            .staysInList(page)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            // Nothing of the tab under it shows around the bar.
                            .background(Backdrop().underBars())
                            .overlay(alignment: .leading) { if !film(room) { EdgeSwipe { nav.leave() } } }
                            .transition(Moves.from(.bottom, calm))
                            .zIndex(2)
                    }
                }
                .animation(Moves.change(calm), value: nav.page != nil)
            }
            // Over the pages and not beside them: a pushed page would take its touches.
            .overlay(alignment: .leading) { if room.kind != .narrow, !film(room) { Rail(names: room.kind == .wide) } }
            .overlay(alignment: .bottom) {
                ZStack(alignment: .bottom) {
                    // A sheet says messages itself; here they would be under it. In a place of its own: whatever
                    // comes and goes there, the bar under it doesn't move.
                    OverBar(mini: mini, messages: nav.sheet == nil && nav.covering == nil && !film(room) && !asked)
                        .padding(.bottom, bottomBar(room) ? BottomBar.height(g.safeAreaInsets.bottom) + 14 : 0)
                    if bottomBar(room) { BottomBar(safe: g.safeAreaInsets.bottom, overPage: overPage) }
                }
                .padding(.bottom, bottomBar(room) ? 0 : 16)
                .padding(.leading, room.rail)
                // Beside the picked download, never over its buttons.
                .padding(.trailing, beside ? room.detail : 0)
                .animation(Moves.change(calm), value: beside)
                .animation(Moves.change(calm), value: bottomBar(room))
                .animation(Moves.change(calm), value: mini)
            }
            .sheet(isPresented: Binding { nav.sheet != nil } set: { if !$0 { nav.closed() } }) { SheetHost() }
            .fullScreenCover(item: $nav.covering) { CoverView(cover: $0) }
            .environment(\.room, room)
            .onChange(of: room.kind, initial: true) { nav.fit(wide: room.kind == .wide) }
        }
        .stillUnderKeyboard()
        .onAppear {
            opened.insert(nav.tab)
            nav.goesOn = { [store] id in
                let path = id.hasPrefix("/") ? id : store.item(id)?.path ?? ""
                if FileBin.shared.has(path) { return nil }
                // The page of the player shows what plays now; when it was closed there is no page either.
                if path.isEmpty || [.video, .music].contains(FileKind(path: path)) { return Player.shared.media?.id }
                return FileManager.default.fileExists(atPath: path) ? id : nil
            }
            nav.isPicture = { [store] in FileKind(name: $0.hasPrefix("/") ? $0 : store.item($0)?.path ?? "") == .picture }
        }
        .task { await Slip.shared.follow(store) }
        // Converting, a GIF or a ZIP can take minutes: its end is said wherever the user is by then. What
        // went wrong stands on its card in Files until it is closed.
        .task { for await case .mediaJob(let job) in store.events() where job.state == .done { made(job) } }
        .onChange(of: nav.tab) { _, tab in opened.insert(tab) }
        // Without this the name would replace those of everything inside.
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("home")
    }

    private func made(_ job: MediaJob) {
        // The player goes on with it by itself.
        guard let out = job.output, Player.shared.media?.path != out else { return }
        let name = (out as NSString).lastPathComponent
        // The end says what it is and which part of the video.
        let short = name.count > 40 ? name.prefix(18) + "…" + name.suffix(20) : name[...]
        let text = t("Done: {name}", ["name": String(short)])
        guard [.video, .music, .picture].contains(FileKind(path: out)) else { return notices.say(text) }
        notices.offer(text, icon: "check", tone: .success, button: t("Open")) { [nav] in
            guard FileManager.default.fileExists(atPath: out) else { return }
            nav.cover = .player(out)
        }
    }

    private func room(_ g: GeometryProxy) -> Room {
        var r = Room(size: g.size)
        if bottomBar(r) { r.bar = BottomBar.height(g.safeAreaInsets.bottom) }
        if mini { r.bar += MiniPlayer.height + (bottomBar(r) ? 14 : 16) }
        r.rail = r.kind == .narrow || film(r) ? 0 : r.kind == .wide ? 220 : 84
        return r
    }

    /// The bar of a phone. It is there on every screen and always looks the same; only a video in
    /// the full screen is without it (and what covers the whole window, see `Navigation.covering`).
    private func bottomBar(_ room: Room) -> Bool { room.kind == .narrow && !film(room) }

    /// The picked download stands right of the list.
    private var beside: Bool {
        guard nav.tab == .downloads, nav.picked != nil, nav.page == nil else { return false }
        if let last = nav.paths[.downloads]?.last { if case .downloads = last { return true } else { return false } }
        return true
    }

    /// A video fills the whole window.
    private func film(_ room: Room) -> Bool { nav.page != nil && Player.shared.hasPicture && Player.shared.media != nil && (Player.shared.full || room.low) }

    /// A page has a question. A card of another download would lie over its buttons, so it waits.
    private var asked: Bool { nav.tab == .browser && nav.page == nil && BrowserModel.shared.current?.asks.isEmpty == false }

    /// Something plays and its page isn't on the screen.
    private var mini: Bool { Player.shared.isMini && nav.page == nil }

    /// One is there at once and the other gone: in a cross-fade a part of the one that was left was seen
    /// over the new one.
    private func tabs(_ room: Room) -> some View {
        ZStack {
            ForEach(Navigation.Tab.allCases, id: \.self) { tab in
                if opened.contains(tab) || tab == nav.tab {
                    let on = tab == nav.tab && nav.page == nil
                    TabRoot(tab: tab)
                        // Under the page of a video it stays drawn: that one comes up over it.
                        .opacity(tab == nav.tab ? 1 : 0)
                        .allowsHitTesting(on)
                        .accessibilityHidden(!on)
                        .zIndex(tab == nav.tab ? 1 : 0)
                }
            }
        }
    }
}

/// One tab with the screens pushed over its first one.
private struct TabRoot: View {
    let tab: Navigation.Tab
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme
    @Environment(\.scenePhase) private var phase

    /// Nothing lies over this tab, and Prism is on the screen.
    private var seen: Bool { nav.tab == tab && nav.page == nil && nav.cover == nil && phase != .background }

    var body: some View {
        NavigationStack(path: nav.path(tab)) {
            ZStack {
                Backdrop().underBars()
                switch tab {
                case .downloads: DownloadsScreen()
                case .files: FilesScreen()
                case .browser: BrowserScreen()
                case .send: SendScreen()
                case .settings: SettingsScreen()
                }
            }
            // Under a page that was pushed over it, it rests too.
            .environment(\.isShown, seen && nav.paths[tab]?.isEmpty != false)
            .toolbar(.hidden, for: .navigationBar)
            .navigationDestination(for: Navigation.Route.self) { route in
                switch route {
                case .downloads, .files: RouteView(route: route).frame(maxWidth: .infinity, maxHeight: .infinity).background { Backdrop().underBars() }.ownHeader()
                default: RouteView(route: route).pushedPage { SettingsPart.name(of: route) }
                }
            }
        }
        .stackToEdges()
        .environment(\.isShown, seen)
    }
}

extension View {
    /// A page pushed over another one: its own background from edge to edge, the way back and its name in
    /// one row.
    /// `name`: known before the page is there; then it has them itself (`PageHeader`), as the lists of
    /// downloads and files do. Without it they are in the system's bar. Asked in the page: after a
    /// restart Settings are read later than it opens.
    func pushedPage(name: @escaping () -> String? = { nil }) -> some View { modifier(PushedPage(name: name)) }
}

private struct PushedPage: ViewModifier {
    let name: () -> String?
    @Environment(\.theme) private var theme
    @Environment(\.dismiss) private var dismiss

    /// The system always draws its way back as glass; with glass off Prism's own solid one is there.
    private var own: Bool { Look.liquid && !theme.glass }

    func body(content: Content) -> some View {
        let title = name()
        content
            .environment(\.paneTitle, title)
            .environment(\.paneBack, title != nil)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background { Backdrop().underBars() }
            .navigationBarTitleDisplayMode(.inline)
            .toolbar(title == nil ? .automatic : .hidden, for: .navigationBar)
            .clearBar(solid: theme.glass ? nil : theme.page)
            .navigationBarBackButtonHidden(own)
            .leadingInBar(own) { IconButton("chevron-left", t("Back")) { dismiss() } }
            .background { if own || title != nil { SwipeBack() } }
    }
}

/// The edge of a page that isn't on the system's stack: swiped to the right it does what the arrow
/// at the top does.
struct EdgeSwipe: View {
    let back: () -> Void

    var body: some View {
        Color.clear
            .frame(width: 20)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 12).onEnded { if $0.translation.width > 60, abs($0.translation.height) < 120 { back() } })
            .accessibilityHidden(true)
    }
}

/// Swiping from the edge goes back also when the system's own button is hidden.
private struct SwipeBack: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Host { Host() }
    func updateUIViewController(_ host: Host, context: Context) {}

    final class Host: UIViewController, UIGestureRecognizerDelegate {
        private weak var before: (any UIGestureRecognizerDelegate)?

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            guard let swipe = navigationController?.interactivePopGestureRecognizer, swipe.delegate !== self else { return }
            before = swipe.delegate
            swipe.delegate = self
            swipe.isEnabled = true
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            if let swipe = navigationController?.interactivePopGestureRecognizer, swipe.delegate === self { swipe.delegate = before }
        }

        func gestureRecognizerShouldBegin(_: UIGestureRecognizer) -> Bool { (navigationController?.viewControllers.count ?? 0) > 1 }
    }
}

private struct ShownKey: EnvironmentKey {
    static let defaultValue = true
}

extension EnvironmentValues {
    /// This tab is the one on the screen. Others must not animate or play.
    var isShown: Bool {
        get { self[ShownKey.self] }
        set { self[ShownKey.self] = newValue }
    }
}

// ----- the bars

extension Navigation.Tab {
    var title: String {
        switch self {
        case .downloads: t("Downloads")
        case .files: t("Files")
        case .browser: t("Browser")
        case .send: t("Prism Send")
        case .settings: t("Settings")
        }
    }

    var icon: String {
        switch self {
        case .downloads: "download"
        case .files: "folder"
        case .browser: "globe"
        case .send: "send"
        case .settings: "settings"
        }
    }
}

/// The bar of a phone: Downloads, Files, +, Browser, Prism Send. It is on every screen, always as high and
/// in the same place: only the light and the colours in it change.
struct BottomBar: View {
    static func height(_ safe: CGFloat) -> CGFloat { 70 + bottom(safe) - safe }
    /// Under the bar: 22 above the edge of the screen, less where there is no home indicator.
    private static func bottom(_ safe: CGFloat) -> CGFloat { safe > 0 ? max(22, safe - 10) : 12 }

    let safe: CGFloat
    /// A stranger's page is under it, which can have any colour.
    var overPage = false
    @Environment(Navigation.self) private var nav
    @Environment(\.calm) private var calm

    var body: some View {
        HStack(spacing: 0) {
            BarTab(tab: .downloads)
            BarTab(tab: .files)
            AddButton().frame(maxWidth: .infinity)
            BarTab(tab: .browser)
            BarTab(tab: .send)
        }
        .padding(.horizontal, 6)
        .frame(maxWidth: 480)
        .frame(height: 70)
        // Only the light glides: moved with it, the icons and names jumped at each tap.
        .background {
            TabLight(tab: nav.lit).animation(calm ? .easeOut(duration: 0.12) : .smooth(duration: 0.28), value: nav.lit)
                .padding(.horizontal, 6).clipShape(RoundedRectangle(cornerRadius: Look.bar, style: .continuous))
        }
        .surface(.card)
        .modifier(BarPlate(overPage: overPage, radius: Look.bar))
        .overlay { RayFlight().padding(.horizontal, 6).allowsHitTesting(false) }
        .padding(.horizontal, 16)
        .frame(maxWidth: .infinity)
        // What lies under the bar doesn't mix with its names, and ends softly at the edge. Never higher than
        // the bar: a message, the slip or the buttons of a selection above it would be half dark.
        .background(alignment: .bottom) {
            EdgeVeil(edge: .bottom, solid: 0.5).frame(height: 70 + Self.bottom(safe)).offset(y: Self.bottom(safe)).toEdge(.bottom).opacity(overPage ? 0 : 1)
        }
        .padding(.bottom, Self.bottom(safe) - safe)
        .transition(Moves.from(.bottom, calm))
    }
}

extension View {
    /// The plate of what stands above the bar for a while: nothing shows through that could be mixed with
    /// its words, over a list and over any web page, and a shadow lifts it from what is under it.
    func floats(radius: CGFloat = 24) -> some View { modifier(Floating(radius: radius)) }
}

private struct Floating: ViewModifier {
    let radius: CGFloat
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content.surface(.card)
            .background {
                shape.fill(theme.overlay).shadow(color: .black.opacity(theme.lightweight ? 0 : theme.dark ? 0.5 : 0.16), radius: 16, y: 6)
            }
            .overlay { shape.strokeBorder(theme.border, lineWidth: 1) }
    }
}

/// The glass of what floats at the bottom, readable also over a web page of any colour. What stands on it
/// stays the same whatever is under it: with two different plates the whole bar was made anew.
struct BarPlate: ViewModifier {
    let overPage: Bool
    let radius: CGFloat
    func body(content: Content) -> some View {
        content.overPage(.bar, in: RoundedRectangle(cornerRadius: radius, style: .continuous), on: overPage)
    }
}

extension Navigation.Tab {
    /// Each part of the app has its beam, always the same.
    var ray: Int {
        switch self {
        case .downloads: 0
        case .files: 1
        case .browser: 2
        case .send: 3
        case .settings: 4
        }
    }
}

/// The light on the open tab: it shines from the upper edge of the bar in the colour of that tab, and glides
/// to the next one.
private struct TabLight: View {
    let tab: Navigation.Tab
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        GeometryReader { g in
            let light = theme.ray(tab.ray)
            ZStack(alignment: .top) {
                Cone().fill(LinearGradient(colors: [light.opacity(theme.dark ? 0.42 : 0.34), light.opacity(0)], startPoint: .top, endPoint: .bottom))
                    .frame(width: 80, height: min(g.size.height, 60))
                UnevenRoundedRectangle(bottomLeadingRadius: 4, bottomTrailingRadius: 4, style: .continuous).fill(light)
                    .frame(width: 46, height: 4)
                    .shadow(color: light.opacity(theme.lightweight ? 0 : 0.9), radius: 7)
            }
            .frame(width: 80)
            // Five equal places; the third one has the button "+".
            .offset(x: g.size.width / 5 * (Double(place) + 0.5) - 40)
            .id(calm ? tab : .downloads)
            .transition(.opacity)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private var place: Int {
        switch tab {
        case .downloads, .settings: 0
        case .files: 1
        case .browser: 3
        case .send: 4
        }
    }

    private nonisolated struct Cone: Shape {
        func path(in r: CGRect) -> SwiftUI.Path {
            SwiftUI.Path { p in
                p.move(to: CGPoint(x: r.minX + r.width * 0.23, y: r.minY))
                p.addLine(to: CGPoint(x: r.minX + r.width * 0.77, y: r.minY))
                p.addLine(to: CGPoint(x: r.maxX, y: r.maxY))
                p.addLine(to: CGPoint(x: r.minX, y: r.maxY))
                p.closeSubpath()
            }
        }
    }
}

private struct BarTab: View {
    let tab: Navigation.Tab
    @Environment(Navigation.self) private var nav
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        let on = tab == nav.lit
        Button { nav.tap(tab) } label: {
            VStack(spacing: 4) {
                if tab == .downloads { DownloadsMark() } else { Icon(tab.icon, size: 23, grows: false) }
                // The same letters whether it is open or not: bold ones are wider, and the name jumped.
                Text(tab.title).type(.tinyBold, most: 1.1, still: true).lineLimit(1).minimumScaleFactor(0.75).padding(.horizontal, 2)
            }
            .foregroundStyle(on ? theme.rayInk(tab.ray) : theme.text2)
            .frame(maxWidth: .infinity, minHeight: 58)
            .contentShape(Rectangle())
        }
        .buttonStyle(StillStyle())
        .accessibilityElement()
        .accessibilityLabel(tab.title)
        .accessibilityValue(tab == .downloads && store.glance.count > 0 ? t("{count} downloads", ["count": store.glance.count]) : "")
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("tab.\(tab.rawValue)")
        .shownLarge(tab.title, icon: tab.icon)
    }
}

/// The icon of Downloads. While something runs, a ring around it says how far all of it is and a
/// number how many there are; for a moment it lights up when a new one has come.
private struct DownloadsMark: View {
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @State private var lit = false
    private let slip = Slip.shared

    var body: some View {
        // Only whole percents: this stands in the bar on every screen, over glass.
        let a = store.glance
        let runs = a.count > 0
        Icon("download", size: runs ? 16 : 23, grows: false)
            .frame(width: 23, height: 23)
            .background {
                if lit { Circle().fill(theme.accent.opacity(0.45)).blur(radius: 9).padding(-14).transition(.opacity) }
            }
            .overlay { if runs { ProgressRing(fraction: a.percent.map { Double($0) / 100 }, width: 2.5, still: true).frame(width: 31, height: 31).transition(.opacity) } }
            .overlay(alignment: .topTrailing) { Badge(count: a.count).offset(x: 15, y: -9) }
            .offset(y: runs ? -1 : 0)
            .scaleEffect(lit && !calm ? 1.12 : 1)
            .animation(Moves.change(calm), value: runs)
            .onChange(of: slip.arrivals) { flash() }
    }

    /// When the ray gets here.
    private func flash() {
        withAnimation(.easeOut(duration: 0.16).delay(calm ? 0 : RayFlight.time * 0.8)) { lit = true }
        withAnimation(.easeOut(duration: 0.7).delay(calm ? 0.5 : RayFlight.time + 0.25)) { lit = false }
    }
}

/// How far something is, as a thin ring; a part of it goes round while that isn't known.
struct ProgressRing: View {
    let fraction: Double?
    var width: CGFloat = 3
    /// Nothing goes round, for a place that is always on the screen.
    var still = false
    /// On a ground of its own; else the accent.
    var ink: Color?
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        ZStack {
            Circle().stroke((ink ?? theme.accent).opacity(0.24), lineWidth: width)
            if let fraction {
                Circle().trim(from: 0, to: max(0.02, min(1, fraction))).stroke((ink ?? theme.accent), style: StrokeStyle(lineWidth: width, lineCap: .round)).rotationEffect(.degrees(-90))
            } else if calm || still {
                Circle().trim(from: 0, to: 0.25).stroke((ink ?? theme.accent), style: StrokeStyle(lineWidth: width, lineCap: .round)).rotationEffect(.degrees(-90))
            } else {
                TimelineView(.animation(minimumInterval: 1 / 30)) { time in
                    let turn = time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1.2) / 1.2
                    Circle().trim(from: 0, to: 0.25).stroke((ink ?? theme.accent), style: StrokeStyle(lineWidth: width, lineCap: .round)).rotationEffect(.degrees(360 * turn - 90))
                }
            }
        }
        .padding(width / 2)
        .accessibilityHidden(true)
    }
}

/// A new download: once a ray flies from the slip above the bar to the icon of Downloads. Nothing
/// moves with Reduce Motion; then the icon only lights up.
private struct RayFlight: View {
    static let time = 0.55
    @State private var at: CGFloat = 0
    @State private var flies = false
    private let slip = Slip.shared
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme

    var body: some View {
        GeometryReader { g in
            let end = CGPoint(x: g.size.width / 10, y: g.size.height * 0.38)
            let start = CGPoint(x: g.size.width * 0.86, y: -64)
            if flies {
                ZStack {
                    Ray(from: start, to: end, at: at).stroke(theme.accent, style: StrokeStyle(lineWidth: 7, lineCap: .round)).blur(radius: 6)
                    Ray(from: start, to: end, at: at).stroke(
                        LinearGradient(colors: [theme.ray(0), theme.ray(1), theme.ray(2), .white], startPoint: .trailing, endPoint: .leading), style: StrokeStyle(lineWidth: 3, lineCap: .round)
                    )
                }
            }
        }
        .onChange(of: slip.arrivals) { fly() }
        .accessibilityHidden(true)
    }

    private func fly() {
        guard !calm, !flies else { return }
        at = 0
        flies = true
        withAnimation(.easeIn(duration: Self.time)) { at = 1 }
        Task {
            try? await Task.sleep(for: .seconds(Self.time + 0.05))
            flies = false
        }
    }

    /// A piece of the way, a third of it long.
    private nonisolated struct Ray: Shape {
        let from, to: CGPoint
        var at: CGFloat
        var animatableData: CGFloat {
            get { at }
            set { at = newValue }
        }

        func path(in _: CGRect) -> SwiftUI.Path {
            SwiftUI.Path { p in
                p.move(to: from)
                p.addQuadCurve(to: to, control: CGPoint(x: from.x * 0.42, y: from.y - 26))
            }
            .trimmedPath(from: max(0, at * 1.35 - 0.35), to: min(1, at * 1.35))
        }
    }
}

private struct Badge: View {
    let count: UInt32
    @Environment(\.theme) private var theme

    var body: some View {
        if count > 0 {
            Text(count > 99 ? "99+" : "\(count)").type(.tiny, digits: true, most: 1, still: true)
                .foregroundStyle(theme.onSolid)
                .padding(.horizontal, 5)
                .frame(minWidth: 18, minHeight: 18)
                .background(theme.solid, in: Capsule())
        }
    }
}

/// + opens "Add download".
struct AddButton: View {
    var wide = false
    private static let side: CGFloat = 54
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    var body: some View {
        Button { nav.sheet = .add(nav.draft) } label: {
            HStack(spacing: 10) {
                Icon("plus", size: 26, grows: false)
                if wide { Text(t("Add download")).type(.button) }
            }
            .foregroundStyle(theme.onSolid)
            .frame(maxWidth: wide ? .infinity : nil)
            .frame(width: wide ? nil : Self.side, height: Self.side)
            .background {
                RoundedRectangle(cornerRadius: 19, style: .continuous).fill(.clear)
                    .glass(.accent, in: RoundedRectangle(cornerRadius: 19, style: .continuous))
                    .shadow(color: theme.solid.opacity(theme.lightweight ? 0 : 0.4), radius: 10, y: 4)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle())
        .accessibilityLabel(t("Add download"))
        .accessibilityIdentifier("add")
    }
}

/// The rail of wider windows: + on top, the tabs, Settings at the bottom.
private struct Rail: View {
    let names: Bool
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 6) {
            if names {
                HStack(spacing: 10) {
                    PrismMark(size: 28, white: theme.dark)
                    Text("Prism").type(.title2)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 12)
                .accessibilityHidden(true)
            }
            AddButton(wide: names).padding(.bottom, 12)
            ForEach([Navigation.Tab.downloads, .files, .browser, .send], id: \.self) { RailTab(tab: $0, name: names) }
            Spacer(minLength: 0)
            RailTab(tab: .settings, name: names)
        }
        .padding(.horizontal, names ? 10 : 4)
        .padding(.vertical, 12)
        .frame(maxHeight: .infinity)
        .glassPlate(radius: 28)
        .padding(.leading, 10)
        .padding(.vertical, 10)
        .padding(.trailing, 2)
        .frame(width: names ? 220 : 84)
    }
}

private struct RailTab: View {
    let tab: Navigation.Tab
    let name: Bool
    @Environment(Navigation.self) private var nav
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        let on = nav.tab == tab
        Button { nav.tap(tab) } label: {
            SwiftUI.Group {
                if name {
                    HStack(spacing: 12) {
                        mark
                        Text(tab.title).type(.label).fontWeight(.semibold).lineLimit(2)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 14)
                } else {
                    // The word under it, as in the bar of a phone.
                    VStack(spacing: 4) {
                        mark
                        Text(tab.title).type(.tinyBold, most: 1.1, still: true).lineLimit(1).minimumScaleFactor(0.7)
                    }
                    .padding(.horizontal, 2)
                }
            }
            .frame(maxWidth: .infinity, minHeight: name ? 50 : 58)
            .foregroundStyle(on ? tab == .settings ? theme.accent : theme.rayInk(tab.ray) : theme.text2)
            .background(alignment: .leading) { if on { light.transition(.opacity) } }
            .animation(.easeOut(duration: 0.18), value: on)
            .contentShape(Rectangle())
        }
        .buttonStyle(StillStyle())
        .hoverEffect(.highlight)
        .accessibilityElement()
        .accessibilityLabel(tab.title)
        .accessibilityValue(tab == .downloads && store.glance.count > 0 ? t("{count} downloads", ["count": store.glance.count]) : "")
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier(tab == .settings ? "settings" : "tab.\(tab.rawValue)")
    }

    /// As in the bar of a phone, here from the edge at the side.
    private var light: some View {
        let ray = tab == .settings ? theme.accent : theme.ray(tab.ray)
        return ZStack(alignment: .leading) {
            LinearGradient(colors: [ray.opacity(theme.dark ? 0.34 : 0.28), ray.opacity(0.04)], startPoint: .leading, endPoint: .trailing)
                .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
            // On the edge of the rail, not under the name.
            Capsule().fill(ray).frame(width: 3.5, height: 32).shadow(color: ray.opacity(theme.lightweight ? 0 : 0.9), radius: 6).offset(x: -4)
        }
    }

    @ViewBuilder private var mark: some View {
        if tab == .downloads { DownloadsMark() } else { Icon(tab.icon, size: 23, grows: false) }
    }
}
