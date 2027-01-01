import PrismCore
import PrismShared
import SwiftUI

/// The sheets of the browser, one at a time.
struct BrowserSheet: View {
    let browser: BrowserModel

    var body: some View {
        switch browser.shownSheet {
        case .menu: MenuPanel(browser: browser)
        case .finds: FindsPanel(browser: browser)
        case .bookmarks: LibraryPanel(browser: browser, part: .bookmarks)
        case .history: LibraryPanel(browser: browser, part: .history)
        case .view: ViewPanel(browser: browser)
        case .site: SitePanel(browser: browser)
        case .account: AccountPanel(browser: browser)
        }
    }
}

/// Everything about the page and the browser.
private struct MenuPanel: View {
    let browser: BrowserModel
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var size
    @Environment(\.calm) private var calm
    @State private var more = false

    var body: some View {
        let tab = browser.current
        let page = tab.map { !$0.atStart && !$0.url.isEmpty } ?? false
        let isPrivate = tab?.isPrivate ?? false
        Panel(page ? tab?.host ?? "" : t("Prism Browser")) {
            VStack(alignment: .leading, spacing: 14) {
                if page, let tab {
                    let marked = browser.bookmark(of: tab.url) != nil
                    LazyVGrid(columns: size.isAccessibilitySize ? [GridItem(.flexible())] : [GridItem(.adaptive(minimum: 74), spacing: 8, alignment: .top)], spacing: 8) {
                        tile(t("Home"), "home") { browser.sheet = nil; browser.toStart() }.accessibilityLabel(t("Home")).accessibilityIdentifier("browser.home")
                        tile(t("Forward"), "arrow-right") { browser.sheet = nil; browser.forward() }.disabled(!tab.forward).opacity(tab.forward ? 1 : 0.4)
                        // The core keeps nothing of private tabs.
                        if !isPrivate {
                            tile(marked ? t("Saved") : t("Bookmark"), "star", on: marked) { await browser.toggleBookmark() }
                                .accessibilityLabel(marked ? t("Remove from bookmarks") : t("Add to bookmarks"))
                        }
                        tile(t("Share"), "share-up") { browser.share(tab.url) }
                    }
                }
                VStack(spacing: 0) {
                    if page, let tab, !FindsText(finds: tab.finds, hidden: tab.hiddenVideo).nothing {
                        row(t("On this page"), "download") { browser.sheet = .finds }
                    }
                    if page, let tab, tubeTarget(url: tab.url) != nil {
                        row(t("Open in Prism Tube"), "play") { browser.openTube(tab.url) }.accessibilityIdentifier("browser.menu.tube")
                    }
                    row(t("New tab"), "plus") { browser.sheet = nil; browser.newTab() }
                    row(t("New private tab"), "eye-off") { browser.sheet = nil; browser.newTab(isPrivate: true) }
                    Hairline().padding(.vertical, 4)
                    row(t("Bookmarks"), "star-list") { browser.sheet = .bookmarks }
                    row(t("History"), "history") { browser.sheet = .history }
                    // What few people look for is one tap further.
                    if page, !more {
                        Hairline().padding(.vertical, 4)
                        Button { withAnimation(Moves.change(calm)) { more = true } } label: {
                            HStack(spacing: 14) {
                                Icon("more", size: 21).foregroundStyle(theme.text2)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(t("More options")).type(.body)
                                    Text(t("Find on page, desktop site, text size…")).type(.caption).foregroundStyle(theme.text2)
                                }
                                Spacer(minLength: 0)
                                Icon("chevron-down", size: 18).foregroundStyle(theme.text3)
                            }
                            .frame(minHeight: 60)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(PressStyle(scale: 0.99))
                        .accessibilityIdentifier("browser.menu.more")
                    }
                    if page, more, let tab {
                        Hairline().padding(.vertical, 4)
                        row(t("Find on page"), "search") { browser.leave { tab.page?.find() } }
                        row(t("Copy address"), "copy") { browser.copy(tab.url); browser.sheet = nil }
                        Toggle(isOn: Binding { tab.desktop } set: { browser.desktop($0) }) { name(t("Desktop site"), "monitor") }.toggleStyle(.prism).frame(minHeight: 52)
                        if !isPrivate {
                            let pinned = browser.bookmark(of: tab.url)?.pinned ?? false
                            row(pinned ? t("Remove from the start page") : t("Pin to the start page"), "pin") { Task { await browser.pin(!pinned) } }
                        }
                        row(t("Look of pages"), "sun") { browser.sheet = .view }
                    }
                    if !page {
                        Hairline().padding(.vertical, 4)
                        row(t("Look of pages"), "sun") { browser.sheet = .view }
                    }
                    if !page || more { row(t("Browser settings"), "settings") { browser.leave { nav.open(settings: "prismBrowser") } } }
                }
            }
        }
    }

    private func tile(_ title: String, _ icon: String, on: Bool = false, _ action: @escaping () async -> Void) -> some View {
        let long = size.isAccessibilitySize
        let layout = long ? AnyLayout(HStackLayout(spacing: 14)) : AnyLayout(VStackLayout(spacing: 6))
        return OnceButton(action: action) { _ in
            layout {
                Icon(icon, size: 22, grows: false).foregroundStyle(on ? theme.accent : theme.text)
                Text(title).type(long ? .body : .tiny, most: 1.5).foregroundStyle(long ? theme.text : theme.text2).multilineTextAlignment(long ? .leading : .center).lineLimit(2).minimumScaleFactor(0.9)
            }
            .padding(.horizontal, long ? 14 : 3)
            .padding(.vertical, long ? 14 : 0)
            .padding(.top, long ? 0 : 12)
            // The icons on one line, also when one of the names needs two.
            .frame(maxWidth: .infinity, minHeight: 74, alignment: long ? .leading : .top)
            .background(on ? theme.selected : theme.control, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(theme.border, lineWidth: 1))
            .contentShape(Rectangle())
        }
    }

    private func name(_ title: String, _ icon: String) -> some View {
        HStack(spacing: 14) {
            Icon(icon, size: 21).foregroundStyle(theme.text2)
            Text(title).type(.body).foregroundStyle(theme.text).multilineTextAlignment(.leading)
        }
    }

    private func row(_ title: String, _ icon: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            name(title, icon).padding(.vertical, size.isAccessibilitySize ? 10 : 0).frame(maxWidth: .infinity, minHeight: 52, alignment: .leading).contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
    }
}

extension FindsText {
    var nothing: Bool { count == 0 && pictures.isEmpty }
}

/// The way to it from Settings, where no page is open.
struct LookOfPages: View {
    @State private var open = false

    var body: some View {
        Card(padding: 0) {
            GoRow(title: t("Look of pages"), hint: t("Text size, dark pages, YouTube links")) { open = true }
                .padding(.horizontal, 16).padding(.vertical, 9)
        }
        .accessibilityIdentifier("settings.pages")
        .sheet(isPresented: $open) { ViewPanel(browser: .shared) }
    }
}

/// How pages look and where links to videos go.
private struct ViewPanel: View {
    let browser: BrowserModel
    @State private var zoom = 100.0

    var body: some View {
        Panel(t("Look of pages")) {
            VStack(alignment: .leading, spacing: 18) {
                ValueSlider(t("Text size"), value: $zoom, range: 50...200, step: 10) { Format.sign(percent: Int($0.rounded())) } done: { browser.zoom(zoom / 100) }
                Toggle(isOn: Binding { browser.darkPages } set: { browser.dark($0) }) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(t("Dark pages")).type(.body)
                        Hint(t("Pages that have a dark look use it with Prism's dark theme."))
                    }
                }
                .toggleStyle(.prism)
                Toggle(isOn: Binding { browser.youtube == "tube" } set: { browser.youtube($0 ? "tube" : "web") }) {
                    Text(t("YouTube links open in Prism Tube")).type(.body)
                }
                .toggleStyle(.prism)
            }
        }
        .onAppear { zoom = (browser.zoom * 100).rounded() }
        .onChange(of: zoom) { _, new in browser.zoom(new / 100) }
    }
}


private struct Hint: View {
    let text: String
    init(_ text: String) { self.text = text }
    @Environment(\.theme) private var theme
    var body: some View { Text(text).type(.caption).foregroundStyle(theme.text2) }
}

/// Who the page is from and what it has stored here.
private struct SitePanel: View {
    let browser: BrowserModel
    @State private var ask: Confirmation?
    @Environment(\.theme) private var theme

    var body: some View {
        if let tab = browser.current {
            let safe = Address.isSafe(tab.url) && tab.failure == nil
            Panel(tab.host) {
                VStack(alignment: .leading, spacing: 14) {
                    HStack(alignment: .top, spacing: 14) {
                        IconTile(safe ? "lock-closed" : "lock-open", tint: safe ? theme.tone(.success) : theme.warning)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(safe ? t("Secure connection") : t("The connection isn't secure")).type(.strong)
                            Hint(safe
                                ? tab.secure || tab.loading ? t("Nobody on the way can read or change what you send here.") : t("A part of the page came over a connection that isn't encrypted.")
                                : t("Others on the network can read and change this page. Don't write passwords or card numbers here."))
                        }
                    }
                    Text(verbatim: tab.url).type(.mono).foregroundStyle(theme.text2).lineLimit(6).selectable()
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } footer: {
                VStack(spacing: 8) {
                    ActionButton(t("Copy address"), icon: "copy", kind: .secondary, wide: true) { browser.copy(tab.url) }
                    ActionButton(t("Delete this site's data"), icon: "trash", kind: .danger, wide: true) {
                        ask = Confirmation(title: t("Delete what {host} has stored?", ["host": tab.host]), text: t("Its cookies and saved data go away and you will be signed out there."), button: t("Delete")) { _ in
                            await browser.clear(site: tab.host, isPrivate: tab.isPrivate)
                            browser.sheet = nil
                        }
                    }
                }
            }
            .confirmation($ask)
        }
    }
}

// ----- on this page

/// Everything that can be downloaded from the page. Nothing is ticked before the user does it, only
/// the one thing there is; the button says what it will do.
private struct FindsPanel: View {
    let browser: BrowserModel
    @State private var picked: Set<String> = []
    @Environment(\.theme) private var theme
    @Environment(PrismStore.self) private var store

    /// The video the page hides has no address of its own.
    private static let hidden = "hidden"

    var body: some View {
        if let tab = browser.current {
            let text = FindsText(finds: tab.finds, hidden: tab.hiddenVideo)
            let all = text.videos + text.audio + text.files + text.pictures
            let chosen = all.filter { picked.contains($0.url) }
            let secret = tab.hiddenVideo && picked.contains(Self.hidden)
            Panel(t("On this page"), subtitle: text.nothing ? nil : t("Pick what you want to download"), height: all.count > 4 ? .half : .fit) {
                if text.nothing {
                    EmptyState(t("Nothing to download here yet"), text: t("Start the video on the page and it appears here. Links to files show by themselves."))
                } else {
                    VStack(alignment: .leading, spacing: 0) {
                        if tab.hiddenVideo {
                            row(Self.hidden, t("The page plays a video"), detail: t("Prism will try to get it from the page's address."), icon: "video", tint: "type-video", stage: tab.url)
                        }
                        part(t("Videos"), text.videos, text)
                        part(t("Audio"), text.audio, text)
                        part(t("Files"), text.files, text)
                        if !text.pictures.isEmpty {
                            header(t("Pictures"), text.pictures)
                            PictureGrid(pictures: text.pictures, picked: $picked, shows: browser.showsPictures(of: tab))
                        }
                    }
                    .animation(nil, value: all)
                    .onAppear { if picked.isEmpty { picked = Self.only(text) } }
                }
            } footer: {
                if !text.nothing {
                    let none = chosen.isEmpty && !secret
                    if none {
                        ActionButton(FindsText.verb([]), kind: .secondary, wide: true) {}.disabled(true).accessibilityIdentifier("finds.none")
                    } else {
                        MobileButtons(title: FindsText.verb(chosen, hidden: secret), need: store.mobileNeed(secret ? nil : FindsText.size(chosen)), size: secret ? nil : FindsText.size(chosen)) { data in
                            browser.leave {}
                            if secret { await browser.download(tab.url, title: tab.name, from: tab, agreed: data) }
                            if !chosen.isEmpty { await browser.download(chosen, from: tab, data: data) }
                        }
                    }
                }
            }
        }
    }

    /// The only thing here; pictures are on every page and don't count.
    private static func only(_ text: FindsText) -> Set<String> {
        guard text.count == 1 else { return [] }
        return [text.hidden ? hidden : (text.videos + text.audio + text.files)[0].url]
    }

    private func header(_ title: String, _ list: [PageFind]) -> some View {
        let urls = Set(list.map(\.url))
        let on = urls.isSubset(of: picked)
        let link = on ? t("Select none") : t("Select all")
        return PartHeader(title, link: list.count > 1 ? link : nil, spoken: "\(title): \(link)") { if on { picked.subtract(urls) } else { picked.formUnion(urls) } }
            .padding(.top, -10)
    }

    /// With a name only when there are more kinds, or more of it to tick at once.
    @ViewBuilder private func part(_ title: String, _ list: [PageFind], _ text: FindsText) -> some View {
        if !list.isEmpty {
            if list.count > 2 || list.count < text.count && text.count > 4 || !text.pictures.isEmpty { header(title, list) }
            LazyVStack(spacing: 0) {
                ForEach(list, id: \.url) { f in row(f.url, f.name, detail: detail(f), icon: f.icon, tint: f.tint, stage: f.url) }
            }
        }
    }

    private func row(_ id: String, _ name: String, detail: String?, icon: String, tint: String, stage url: String) -> some View {
        let on = picked.contains(id)
        return Staged(url: url) { stage in
            HStack(spacing: 4) {
                Button { if on { picked.remove(id) } else { picked.insert(id) } } label: {
                    HStack(spacing: 12) {
                        Thumbnail(icon: icon, tint: tint, width: 44, height: 44)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(name).type(.strong).lineLimit(2).truncationMode(.middle)
                            if let d = stage.said ?? detail { Text(d).type(.caption, digits: true).foregroundStyle(stage.moves ? theme.accent : stage.isBad ? theme.danger : theme.text2) }
                        }
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        if stage == .none { CheckMark(on: on) }
                    }
                    .padding(.vertical, 6)
                    .frame(minHeight: 60)
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle(scale: 0.99))
                .accessibilityAddTraits(on ? .isSelected : [])
                // It is in the list already: how it goes, or a way to it.
                if stage != .none { StageIcon(stage: stage, name: name) {} }
            }
        }
    }

    private func detail(_ f: PageFind) -> String? {
        var parts: [String] = []
        if let label = f.label, !label.isEmpty { parts.append(label) }
        if let size = f.size { parts.append(Format.bytes(size)) }
        if f.kind == .stream { parts.append(t("Stream")) }
        let host = Address.host(f.url)
        if parts.isEmpty, !host.isEmpty { parts.append(host) }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

private struct PictureGrid: View {
    let pictures: [PageFind]
    @Binding var picked: Set<String>
    /// Loading them again is all right here; else only their names stand in the grid.
    let shows: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 88, maximum: 130), spacing: 8, alignment: .top)], spacing: 10) {
            ForEach(pictures, id: \.url) { p in
                let on = picked.contains(p.url)
                Button { if on { picked.remove(p.url) } else { picked.insert(p.url) } } label: {
                    VStack(spacing: 5) {
                        Thumbnail(picture: shows ? p.url : nil, icon: p.icon, tint: p.tint, width: 88, height: 88)
                            .overlay(RoundedRectangle(cornerRadius: 88 * 0.26, style: .continuous).strokeBorder(on ? theme.accent : .clear, lineWidth: 3))
                            .overlay(alignment: .topTrailing) { if on { CheckMark(on: true).padding(5) } }
                        Text(p.name).type(.tiny, most: 1.3).foregroundStyle(theme.text2).lineLimit(1).truncationMode(.middle)
                    }
                    .frame(maxWidth: .infinity)
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
                .accessibilityLabel(p.name)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
    }
}
