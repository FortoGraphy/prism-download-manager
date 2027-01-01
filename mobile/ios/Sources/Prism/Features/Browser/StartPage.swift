import PrismCore
import PrismShared
import SwiftUI

/// Where to go: what a new tab shows.
struct StartPage: View {
    let browser: BrowserModel
    let tab: BrowserTab
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        Screen {
            ScreenHeader(tab.isPrivate ? t("Private tab") : t("Prism Browser")) {
                HStack(spacing: 8) {
                    if !tab.isPrivate { AccountButton(browser: browser) }
                    TabsButton(browser: browser, framed: true)
                    if room.kind == .narrow { IconButton("settings", t("Settings")) { nav.go(.settings) }.accessibilityIdentifier("settings") }
                }
            }
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                search
                if let notice = browser.notice { warning(notice).padding(.top, 14) }
                if tab.isPrivate {
                    privacy.padding(.top, 14)
                } else {
                    tube.padding(.top, 14)
                }
                ways.padding(.top, 12)
                pinned
                if let was = aside { way(back: was) { nav.backAside() }.accessibilityIdentifier("browser.aside").padding(.top, 14) }
                if !tab.url.isEmpty { returning.padding(.top, aside == nil ? 14 : 8) }
                if !tab.isPrivate { RecentPages(browser: browser, open: tab.url) }
            }
        }
    }

    /// Where else to go, each with its word.
    private var ways: some View {
        SwiftUI.Group {
            if letters.isAccessibilitySize { VStack(spacing: 8) { tiles } } else { HStack(alignment: .top, spacing: 10) { tiles } }
        }
    }

    @ViewBuilder private var tiles: some View {
        way(t("Bookmarks"), "star") { browser.sheet = .bookmarks }.accessibilityIdentifier("browser.bookmarks")
        way(t("History"), "history") { browser.sheet = .history }.accessibilityIdentifier("browser.history")
        if !tab.isPrivate { way(t("Private (tab)"), "eye-off") { browser.newTab(isPrivate: true) }.accessibilityLabel(t("New private tab")).accessibilityIdentifier("browser.private") }
    }

    private func way(_ title: String, _ icon: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 7) {
                Icon(icon, size: 22, grows: false)
                Text(title).type(.label, most: 1.6).fontWeight(.semibold).lineLimit(1).minimumScaleFactor(0.8)
            }
            .frame(maxWidth: .infinity, minHeight: 74)
            .padding(.horizontal, 6)
            .cardPlate(radius: 20)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.98))
    }

    private var search: some View {
        Button { withAnimation(Moves.quick(calm)) { browser.editing = true } } label: {
            HStack(spacing: 10) {
                Icon("search", size: 20).foregroundStyle(theme.text3)
                Text(t("Search or type an address")).type(.body).foregroundStyle(theme.text3).lineLimit(1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 18)
            .frame(minHeight: 52)
            .glassCapsule(.control)
            .contentShape(Capsule())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityAddTraits(.isSearchField)
        .accessibilityIdentifier("browser.address")
    }

    /// What of Prism Tube was open when the user went to another tab: a video that still plays, or Tube itself.
    private var aside: String? {
        guard !tab.isPrivate, let was = nav.aside else { return nil }
        if let page = was.page, let id = nav.goesOn(page) { return Player.shared.media.flatMap { $0.id == id ? $0.title : nil } ?? (id as NSString).lastPathComponent }
        return was.path.isEmpty ? nil : t("Prism Tube")
    }

    /// The page the tab had before: "home" doesn't lose it.
    private var returning: some View {
        way(back: tab.name, site: tab.url) { browser.forward() }.accessibilityIdentifier("browser.return")
    }

    private func way(back name: String, site: String? = nil, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Icon("chevron-left", size: 18, grows: false).foregroundStyle(theme.accent)
                if let site { SiteTile(url: site, side: 26) } else { Icon("play", size: 20, grows: false).foregroundStyle(theme.accent).frame(width: 26, height: 26) }
                Text(t("Back to {name}", ["name": name])).type(.strong).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.leading, 12)
            .padding(.trailing, 16)
            .frame(minHeight: 48)
            .background(theme.selected, in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(PressStyle(scale: 0.99))
    }

    private func warning(_ n: PrismCore.Notice) -> some View {
        Card {
            VStack(alignment: .leading, spacing: 10) {
                Text(t(n.text)).type(.body)
                ActionButton(t("Try again"), icon: "retry", kind: .secondary, small: true) { await browser.reopen() }
            }
        }
    }

    private var privacy: some View {
        Card {
            HStack(alignment: .top, spacing: 14) {
                IconTile("eye-off", tint: theme.text2)
                VStack(alignment: .leading, spacing: 6) {
                    Text(t("What you open here isn't remembered")).type(.strong)
                    Text(t("History, cookies and sign-ins are deleted with the last private tab. Downloaded files stay, and your network still sees you.")).type(.caption).foregroundStyle(theme.text2)
                    ActionButton(t("Back to normal browsing"), kind: .secondary, small: true) { browser.toPublic() }.padding(.top, 6).accessibilityIdentifier("browser.public")
                }
            }
        }
    }

    private var tube: some View {
        Button { browser.openTube() } label: { TubeCard() }
            .buttonStyle(PressStyle(scale: 0.985))
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(t("Prism Tube"))
            .accessibilityHint(t("Videos and music, straight to your device"))
            .accessibilityAddTraits(.isButton)
    }

    /// The bookmarks the user pinned here; the others are under their tile.
    @ViewBuilder private var pinned: some View {
        let list = browser.bookmarks.filter(\.pinned)
        if !list.isEmpty {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 68, maximum: 96), spacing: 10, alignment: .top)], alignment: .leading, spacing: 14) {
                ForEach(list, id: \.id) { b in
                    Button { browser.open(b.url) } label: {
                        VStack(spacing: 7) {
                            SiteTile(url: b.url, title: b.title, side: 56)
                            Text(b.title).type(.caption, most: 1.35).foregroundStyle(theme.text2).lineLimit(1)
                        }
                        .frame(maxWidth: .infinity)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(PressStyle())
                    .accessibilityLabel(b.title)
                    .contextMenu { BookmarkMenu(browser: browser, bookmark: b, isPrivate: tab.isPrivate) }
                }
            }
            .padding(.top, 20)
        }
    }
}

/// The last pages: three of them, and the others once somebody asks.
private struct RecentPages: View {
    let browser: BrowserModel
    /// The open page is above already.
    let open: String
    @State private var all = false
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    private static let few = 2

    var body: some View {
        let list = browser.recent.filter { $0.url != open }
        VStack(alignment: .leading, spacing: 0) {
            if !list.isEmpty {
                SectionHeader(t("Recently visited"))
                let shown = all ? list : Array(list.prefix(Self.few))
                VStack(spacing: 0) {
                    ForEach(shown, id: \.id) { v in
                        ListRow(v.title.isEmpty ? v.host : v.title, detail: "\(Address.host(v.url)) · \(Format.ago(v.at))", titleLines: 1, action: { browser.open(v.url) }, leading: { SiteTile(url: v.url, side: 40) }, trailing: { EmptyView() })
                            .padding(.horizontal, 14)
                        if v.id != shown.last?.id { Hairline().padding(.leading, 66) }
                    }
                    if list.count > Self.few {
                        Hairline()
                        more
                    }
                }
                .clipped()
                .cardPlate()
            }
        }
        // It is folded again each time the browser is opened.
        .onChange(of: nav.tab) { all = false }
        .onChange(of: nav.turns) { all = false }
    }

    private var more: some View {
        Button { withAnimation(Moves.change(calm)) { all.toggle() } } label: {
            HStack(spacing: 6) {
                Text(all ? t("Show less") : t("Show more")).type(.label).fontWeight(.semibold)
                Icon("chevron-down", size: 16, grows: false).rotationEffect(.degrees(all ? 180 : 0))
            }
            .foregroundStyle(theme.accent)
            .frame(maxWidth: .infinity, minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(StillStyle())
        .accessibilityIdentifier("browser.more")
    }
}

/// The name of a part with a link at its end; under it when the text is very large.
struct PartHeader: View {
    let title: String
    let link: String?
    var spoken: String?
    let action: () -> Void
    @Environment(\.dynamicTypeSize) private var size
    @Environment(\.theme) private var theme

    init(_ title: String, link: String?, spoken: String? = nil, action: @escaping () -> Void) {
        self.title = title
        self.link = link
        self.spoken = spoken
        self.action = action
    }

    var body: some View {
        if size.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 0) {
                SectionHeader(title)
                button
            }
        } else {
            SectionHeader(title) { button }
        }
    }

    @ViewBuilder private var button: some View {
        if let link {
            Button(action: action) {
                Text(link).type(.label).foregroundStyle(theme.accent).frame(minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(PressStyle())
            .accessibilityLabel(spoken ?? link)
        }
    }
}

/// What can be done with a bookmark, on its tile and in the list.
struct BookmarkMenu: View {
    let browser: BrowserModel
    let bookmark: Bookmark
    var isPrivate = false

    var body: some View {
        MenuItem(t("Open in a new tab"), icon: "plus") { browser.sheet = nil; browser.newTab(bookmark.url, isPrivate: isPrivate) }
        if !isPrivate { MenuItem(t("Open in a private tab"), icon: "eye-off") { browser.sheet = nil; browser.newTab(bookmark.url, isPrivate: true) } }
        MenuItem(t("Copy address"), icon: "copy") { browser.copy(bookmark.url) }
        MenuItem(bookmark.pinned ? t("Remove from the start page") : t("Pin to the start page"), icon: "pin") {
            Task { await browser.save(bookmark, pinned: !bookmark.pinned) }
        }
        MenuItem(t("Delete"), icon: "trash", role: .destructive) { Task { await browser.delete(bookmark) } }
    }
}

/// The way to Prism Tube: its mark with rays that shine over the card, its name, and an arrow that says it opens
/// something.
struct TubeCard: View {
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 24, style: .continuous)
        Group {
            if size.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(spacing: 0) {
                        TubeSign(side: Self.sign)
                        Spacer(minLength: 0)
                        arrow
                    }
                    words
                }
            } else {
                HStack(spacing: 14) {
                    TubeSign(side: Self.sign)
                    words
                    arrow
                }
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, minHeight: 104, alignment: .leading)
        .background { ZStack { theme.dark ? theme.overlay : theme.raised; if !theme.lightweight { glow } } }
        .clipShape(shape)
        .overlay(shape.strokeBorder(theme.dark ? theme.borderStrong : theme.border, lineWidth: 1))
        .contentShape(shape)
    }

    private static let sign: CGFloat = 68

    private var arrow: some View {
        Icon("arrow-right", size: 20, grows: false).foregroundStyle(theme.onSolid)
            .frame(width: 44, height: 44)
            .background(theme.solid, in: Circle())
            .flipsForRightToLeftLayoutDirection(true)
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(t("Prism Tube")).type(.title2, most: 1.8).foregroundStyle(theme.text)
            Text(t("Videos and music, straight to your device")).type(.label, most: 1.8).foregroundStyle(theme.text2)
        }
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// The light of the mark's rays on the card: a fan of their colours that is lost before the arrow.
    private var glow: some View {
        let most = theme.dark ? 0.34 : 0.22
        var colors: [Color] = [theme.ray(0).opacity(0)]
        for i in 0..<4 { colors.append(theme.ray(i).opacity(most)) }
        colors.append(theme.ray(3).opacity(0))
        return GeometryReader { g in
            // From the middle of the mark, however wide or high the card is.
            let from = UnitPoint(x: (16 + Self.sign / 2) / max(1, g.size.width), y: size.isAccessibilitySize ? (16 + Self.sign / 2) / max(1, g.size.height) : 0.5)
            Rectangle().fill(AngularGradient(colors: colors, center: from, startAngle: .degrees(-34), endAngle: .degrees(34)))
                .mask { RadialGradient(colors: [.black, .black.opacity(0)], center: from, startRadius: 30, endRadius: min(460, g.size.width * 0.78)) }
        }
        .allowsHitTesting(false)
    }
}

/// The mark of Prism Tube: a prism that is a play sign. A white beam goes in and comes out in colours. The same
/// in both themes, as the icon of an app.
struct TubeSign: View {
    let side: CGFloat

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: side * 0.27, style: .continuous)
        Canvas { c, s in Self.draw(c, s) }
            .frame(width: side, height: side)
            .background(LinearGradient(colors: [RGBA(hex: "#3a2f86")!.color, RGBA(hex: "#17153a")!.color, RGBA(hex: "#0d2636")!.color], startPoint: .topLeading, endPoint: .bottomTrailing))
            .clipShape(shape)
            .overlay(shape.strokeBorder(.white.opacity(0.2), lineWidth: 1))
            .accessibilityHidden(true)
    }

    /// In a field 64 × 64.
    private static func draw(_ c: GraphicsContext, _ size: CGSize) {
        var c = c
        c.scaleBy(x: size.width / 64, y: size.height / 64)
        func line(_ a: CGPoint, _ b: CGPoint) -> SwiftUI.Path { SwiftUI.Path { $0.move(to: a); $0.addLine(to: b) } }
        let rays: [(String, Double)] = [("#8b7bff", 10), ("#46a8ff", 24.5), ("#2ed3a9", 39.5), ("#f2c14e", 54)]
        for (hex, y) in rays {
            c.stroke(line(CGPoint(x: 40, y: 32 + (y - 32) * 0.22), CGPoint(x: 70, y: y)), with: .color(RGBA(hex: hex)!.color), style: StrokeStyle(lineWidth: 4.6, lineCap: .round))
        }
        c.stroke(line(CGPoint(x: -4, y: 36), CGPoint(x: 22, y: 32)), with: .color(.white.opacity(0.9)), style: StrokeStyle(lineWidth: 2.6, lineCap: .round))
        let prism = SwiftUI.Path { p in p.move(to: CGPoint(x: 21, y: 17)); p.addLine(to: CGPoint(x: 46, y: 32)); p.addLine(to: CGPoint(x: 21, y: 47)); p.closeSubpath() }
        c.fill(prism, with: .color(.white))
        c.stroke(prism, with: .color(.white), style: StrokeStyle(lineWidth: 5, lineJoin: .round))
    }
}
