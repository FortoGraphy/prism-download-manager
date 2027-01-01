import PrismCore
import PrismShared
import SwiftUI

/// All tabs as pictures of their pages.
struct TabGrid: View {
    let browser: BrowserModel
    let safe: CGFloat
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        @Bindable var browser = browser
        let list = browser.overviewPrivate ? browser.privateTabs : browser.publicTabs
        ZStack(alignment: .top) {
            // The pictures fade out under the header.
            grid(list).mask {
                VStack(spacing: 0) {
                    LinearGradient(colors: [.clear, .black], startPoint: UnitPoint(x: 0.5, y: 0.8), endPoint: .bottom).frame(height: 118)
                    Color.black.ignoresSafeArea(edges: .bottom).padding(.bottom, -safe)
                }
            }
            VStack(spacing: 10) {
                HStack(spacing: 10) {
                    IconButton("chevron-left", t("Back")) { done() }.accessibilityIdentifier("browser.tabs.back")
                    Text(t("Tabs")).type(.title2).accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    GlassGroup {
                        HStack(spacing: 8) {
                            Menu {
                                MenuItem(browser.overviewPrivate ? t("Close private tabs") : t("Close all tabs"), icon: "trash", role: .destructive) { browser.closeAll(isPrivate: browser.overviewPrivate) }
                            } label: { IconPlate(icon: "more") }
                                .disabled(list.isEmpty)
                                .accessibilityLabel(t("More options"))
                            IconButton("plus", t("New tab")) { open() }.accessibilityIdentifier("browser.newTab")
                        }
                    }
                }
                Segments(
                t("Tabs"), [
                    .init(false, t("Tabs: {count}", ["count": browser.publicTabs.count]), icon: "grid"),
                    .init(true, t("Private: {count}", ["count": browser.privateTabs.count]), icon: "eye-off"),
                ], value: $browser.overviewPrivate
            )
                .frame(maxWidth: 420)
            }
            .padding(.horizontal, room.margin)
            .padding(.top, 6)
        }
        .background(Backdrop().underBars())
        .overlay(alignment: .leading) { EdgeSwipe { done() } }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape) { done() }
    }

    private func grid(_ list: [BrowserTab]) -> some View {
            ScrollViewReader { scroll in
                ScrollView {
                    if list.isEmpty {
                        EmptyState(t("No private tabs"), text: t("Private tabs have their own cookies and sign-ins. With the last one everything they left on the device is deleted, and nothing goes into the history. Your network and the pages still see you, and downloaded files stay."), button: (t("New private tab"), "plus", { open() }))
                    } else {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: room.size.width < 360 ? 132 : 150, maximum: 240), spacing: 14)], spacing: 16) {
                            ForEach(list) { tab in
                                TabTile(browser: browser, tab: tab, on: tab.id == browser.currentID).id(tab.id)
                            }
                        }
                        .padding(.horizontal, room.margin)
                        .padding(.top, 6)
                        .padding(.bottom, room.bar + 24)
                        .animation(Moves.change(calm), value: list.map(\.id))
                    }
                }
                .contentMargins(.top, 120, for: .scrollContent)
                .onAppear { if let id = browser.currentID { scroll.scrollTo(id, anchor: .center) } }
            }
    }

    private func open() { browser.newTab(isPrivate: browser.overviewPrivate) }

    /// Back to the tab, or to another one when the grid now shows the other kind.
    private func done() {
        let list = browser.overviewPrivate ? browser.privateTabs : browser.publicTabs
        if let current = browser.current, current.isPrivate == browser.overviewPrivate || list.isEmpty {
            browser.select(current)
        } else if let last = list.max(by: { $0.usedAt < $1.usedAt }) {
            browser.select(last)
        }
    }
}

private struct TabTile: View {
    let browser: BrowserModel
    let tab: BrowserTab
    let on: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 18, style: .continuous)
        // Read here too: in the overlay alone it wouldn't draw the tile again.
        let _ = tab.preview
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                if tab.url.isEmpty { PrismMark(size: 20, white: theme.dark) } else { SiteTile(url: tab.url, side: 20) }
                Text(tab.name).type(.tiny, most: 1.4).lineLimit(1).dynamicTypeSize(...DynamicTypeSize.xxxLarge).frame(maxWidth: .infinity, alignment: .leading)
                Button { browser.close(tab) } label: {
                    Icon("close", size: 16, grows: false).foregroundStyle(theme.text2).frame(width: 44, height: 44).contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
                .accessibilityHidden(true)
            }
            .padding(.leading, 10)
            Button { browser.pick(tab) } label: {
                Color.clear
                    .aspectRatio(0.86, contentMode: .fit)
                    .overlay(alignment: .top) { picture }
                    .clipped()
                    .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 1))
        }
        .background(theme.raised)
        .clipShape(shape)
        .overlay(shape.strokeBorder(on ? theme.accent : theme.borderStrong, lineWidth: on ? 2.5 : 1))
        .contentShape(shape)
        .contextMenu {
            MenuItem(t("Close"), icon: "close") { browser.close(tab) }
            if !tab.url.isEmpty { MenuItem(t("Copy address"), icon: "copy") { browser.copy(tab.url) } }
        }
        .task { await browser.readPicture(tab) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(tab.url.isEmpty ? tab.name : "\(tab.name), \(tab.host)")
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction { browser.pick(tab) }
        .accessibilityAction(named: t("Close")) { browser.close(tab) }
        .accessibilityIdentifier("browser.tab")
    }

    @ViewBuilder private var picture: some View {
        if let image = tab.preview {
            Image(uiImage: image).resizable().scaledToFill()
        } else {
            // Never shown yet, or its picture was cleared away by the system.
            VStack(spacing: 10) {
                if tab.url.isEmpty { PrismMark(size: 44, white: theme.dark) } else { SiteTile(url: tab.url, side: 40) }
                VStack(spacing: 2) {
                    Text(tab.name).type(.label, most: 1.3).foregroundStyle(theme.text).lineLimit(3)
                    if !tab.url.isEmpty { Text(verbatim: tab.host).type(.caption, most: 1.3).foregroundStyle(theme.text2).lineLimit(1) }
                }
            }
            .multilineTextAlignment(.center)
            .padding(12)
            .frame(maxWidth: .infinity)
            .aspectRatio(0.86, contentMode: .fit)
        }
    }
}
