import PrismCore
import PrismShared
import SwiftUI

/// Prism Browser. A page from elsewhere in the app waits in `nav.browse`.
struct BrowserScreen: View {
    private let browser = BrowserModel.shared
    @Environment(Navigation.self) private var nav
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.isShown) private var shown

    var body: some View {
        @Bindable var browser = browser
        // Read here, not only in the closure: that alone wouldn't draw this view again.
        let _ = (browser.currentID, browser.saved, browser.overview, browser.overviewPrivate, browser.editing, browser.away)
        GeometryReader { g in
            let safe = safe(g)
            ZStack {
                if let tab = browser.current {
                    PageView(browser: browser, tab: tab, safe: safe).id("page")
                } else if case .failed(let problem) = browser.saved {
                    ProblemState(problem: problem) { _ in await browser.start() }
                }
                if browser.overview { TabGrid(browser: browser, safe: safe.bottom).transition(.opacity) }
                if browser.editing { AddressEditor(browser: browser).transition(.opacity) }
                if browser.away, browser.overview ? browser.overviewPrivate : browser.inPrivate { PrivateCover() }
            }
            .animation(.easeOut(duration: calm ? 0.1 : 0.18), value: browser.overview)
        }
        .sheet(item: $browser.sheet, onDismiss: browser.sheetClosed) { _ in BrowserSheet(browser: browser) }
        .background { if shown { shortcuts } }
        .onChange(of: paper, initial: true) { _, new in nav.paper = new }
        .task {
            await browser.start()
            bring()
            // What came in from outside; a tab from the last time loads when it is shown.
            browser.current.map(browser.wake)
        }
        .onChange(of: nav.browse) {
            // After this drawing, so what it changes is drawn too.
            if browser.saved != .reading { Task { bring() } }
        }
        .task(id: store.settings?.json) { await browser.follow() }
    }

    private func safe(_ g: GeometryProxy) -> EdgeInsets {
        #if !ISIM
        g.safeAreaInsets
        #else
        // In isim a navigation stack says there are none.
        UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first?.windows.first.map { EdgeInsets(top: $0.safeAreaInsets.top, leading: 0, bottom: $0.safeAreaInsets.bottom, trailing: 0) } ?? g.safeAreaInsets
        #endif
    }

    /// A web page is on the screen, not one of Prism's own.
    private var paper: Bool {
        guard !browser.overview, !browser.editing, nav.paths[.browser]?.isEmpty != false, let tab = browser.current, !tab.atStart else { return false }
        return tab.painted && tab.failure == nil && !tab.crashed
    }

    private func bring() {
        guard let url = nav.browse else { return }
        nav.browse = nil
        browser.bring(url)
    }

    /// A keyboard of an iPad.
    private var shortcuts: some View {
        ZStack {
            key(t("New tab"), "t") { browser.newTab(isPrivate: browser.inPrivate) }
            key(t("Close tab"), "w") { if let tab = browser.current { browser.close(tab) } }
            key(t("Search or type an address"), "l") { browser.editing = true }
            key(t("Load again"), "r") { browser.reload() }
            key(t("Find on page"), "f") { browser.current?.page?.find() }
            key(t("Back"), "[") { browser.back() }
            key(t("Forward"), "]") { browser.forward() }
        }
        .frame(width: 0, height: 0)
        .opacity(0)
        .accessibilityHidden(true)
    }

    private func key(_ title: String, _ k: KeyEquivalent, _ action: @escaping () -> Void) -> some View {
        Button(title, action: action).keyboardShortcut(k, modifiers: .command)
    }
}

/// The shown tab: its page from edge to edge, or what stands instead of it, and the bars over it.
private struct PageView: View {
    let browser: BrowserModel
    @Bindable var tab: BrowserTab
    let safe: EdgeInsets
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    /// The hint about signing in to Google was closed.
    @AppStorage("browser.googleHint") private var googleHint = true

    private var top: CGFloat { AddressBar.height(low: room.low) }
    /// A question is never under the start page: a link from elsewhere can ask before its tab has any
    /// page.
    private var atStart: Bool { tab.atStart && tab.asks.isEmpty }

    var body: some View {
        ZStack(alignment: .top) {
            ZStack(alignment: .top) {
                page
                TopEdge(safe: safe.top, height: top)
                VStack(spacing: 8) {
                    AddressBar(browser: browser, tab: tab)
                    hints
                }
            }
            .opacity(atStart ? 0 : 1)
            .allowsHitTesting(!atStart)
            .accessibilityHidden(atStart)
            if atStart { StartPage(browser: browser, tab: tab).background(Backdrop().underBars()) }
        }
        // Not when Prism itself is left: then the system stops the page, and it is there at once afterwards.
        .onChange(of: nav.tab == .browser && nav.page == nil && nav.cover == nil && !tab.atStart, initial: true) { browser.sight(tab, $1) }
        .overlay(alignment: .bottom) {
            // Over the app's bar.
            VStack(spacing: 0) {
                if !tab.atStart, tab.painted, tab.failure == nil, !tab.crashed, tab.asks.isEmpty { FindsBar(browser: browser, tab: tab).id(tab.id) }
            }
        }
    }

    private var seen: Bool { tab.painted && tab.failure == nil && !tab.crashed }

    @ViewBuilder private var hints: some View {
        if let first = tab.blocked.first {
            HintBar(icon: "shield", text: tab.blocked.count == 1 ? t("{site} wanted to open a window", ["site": tab.host]) : t("{count} windows were blocked", ["count": tab.blocked.count]),
                    button: (t("Open"), { browser.openBlocked() })) { tab.blocked = [] }
                .accessibilityHint(Address.host(first))
        }
        if browser.offersTube(tab), !tab.atStart {
            HintBar(icon: "play", text: t("Prism Tube plays it and downloads it"), button: (t("Open"), { browser.openTube(tab.url) })) { browser.youtube("web") }
        }
        if googleHint, tab.host == "accounts.google.com" {
            HintBar(icon: "info", text: t("Google often refuses to sign you in in other browsers than Safari. You can bring your subscriptions into Prism Tube from a file instead."),
                    button: (t("Prism Tube"), { browser.openTube() })) { googleHint = false }
        }
    }

    private var page: some View {
        ZStack {
            (seen ? tab.paper?.color ?? theme.canvas : theme.canvas).ignoresSafeArea().underBars()
            PageHost(page: tab.rests ? nil : tab.page, top: top, bottom: room.bar)
                .edgeToEdge()
                // The page's own swipe has nowhere to go: the same one leads to where it came from.
                .overlay(alignment: .leading) { if !tab.canGoBack { EdgeSwipe { browser.back() } } }
                .opacity(seen ? 1 : 0)
                .accessibilityHidden(!tab.painted || tab.failure != nil || tab.crashed || !tab.asks.isEmpty)
            if let failure = tab.failure {
                ErrorPage(browser: browser, failure: failure).id(failure.url)
            } else if tab.crashed {
                CrashPage(browser: browser)
            }
            if let ask = tab.asks.first {
                AskCard(ask: ask) { answer, silence in
                    if silence { tab.dialogs.silence() }
                    tab.answer(ask, answer)
                }
                .id(ask.id)
                .transition(.opacity)
            }
        }
        .animation(.easeOut(duration: calm ? 0.1 : 0.16), value: tab.asks.first?.id)
    }
}

/// Behind the clock: the page fades out under it, so the time can be read over any page. Without
/// glass it is a plain bar as high as everything that stands there.
struct TopEdge: View {
    /// The part of the window behind the clock, and what stands under it.
    let safe, height: CGFloat
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme

    var body: some View {
        SwiftUI.Group {
            if theme.glass {
                // Whole behind the clock, and gone under the bar: no grey smoke on a white page.
                let steps: [(Double, Double)] = [(0, 0.97), (0.6, 0.95), (0.8, 0.6), (1, 0)]
                LinearGradient(stops: steps.map { .init(color: theme.canvas.opacity($0.1), location: $0.0) }, startPoint: .top, endPoint: .bottom)
                    .frame(height: safe + min(24, height))
            } else {
                theme.canvas.overlay(alignment: .bottom) { Hairline() }.frame(height: safe + height)
            }
        }
        .padding(.top, -safe)
        // Beside the island of a phone on its side; next to the rail of a wider window it ends.
        .padding(.horizontal, room.kind == .narrow ? -60 : 0)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

extension View {
    /// Glass over a page, in the colours of Prism and not of the page. A stranger's page can be white or
    /// black, so it holds nearly all of the theme's own colour and what stands on it can always be read.
    /// `on`: such a page is under it now; without one it is the glass of the app.
    func overPage(_ kind: GlassKind = .control, in shape: some InsettableShape, tint: Color? = nil, on: Bool = true) -> some View { modifier(OverPage(kind: kind, shape: shape, tint: tint, on: on)) }
}

private struct OverPage<S: InsettableShape>: ViewModifier {
    let kind: GlassKind
    let shape: S
    let tint: Color?
    let on: Bool
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        content
            .background {
                if theme.glass { shape.fill(theme.dark ? theme.raised.opacity(0.9) : Color.white.opacity(0.92)).opacity(on ? 1 : 0) }
                if let tint { shape.fill(tint) }
            }
            .glass(kind, in: shape)
    }
}
