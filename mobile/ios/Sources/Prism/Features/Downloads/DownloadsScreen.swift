import PrismCore
import PrismShared
import SwiftUI

/// Home: the prism with what runs, and the list under it. On a phone on its side they stand
/// beside each other, and on a wide window the picked download stands right of the list.
struct DownloadsScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room
    @Environment(\.isShown) private var shown
    @Environment(\.calm) private var calm
    @Environment(\.scenePhase) private var phase
    @State private var stage = HeroStage()
    @State private var home = Home.shared
    /// The hero is out of sight, so its strip stands at the top.
    @State private var away = false
    @State private var job: ItemJob?

    var body: some View {
        SwiftUI.Group {
            if room.low {
                HStack(spacing: 0) {
                    ScrollView {
                        VStack(spacing: 0) {
                            ListHeader(folded: false).padding(.horizontal, 20).padding(.top, 8)
                            hero
                        }
                    }
                    .barSpace()
                    .overlay { TapSink().allowsHitTesting(home.moving) }
                    .frame(width: room.size.width * 0.48)
                    list(top: false)
                }
            } else {
                Columns(open: nav.picked != nil) { nav.picked = nil } main: {
                    list(top: true)
                } detail: {
                    if let id = nav.picked { ItemPanel(id: id).staysInList(id).id(id) }
                }
            }
        }
        .overlay(alignment: .bottom) { bottom }
        .itemJobs($job) { _ in home.stop() }
        .environment(home)
        .onChange(of: store.beams, initial: true) { follow() }
        .onChange(of: home.sweeping) { follow() }
        .onChange(of: store.items.count) { home.forget(notIn: store.items) }
        .onChange(of: store.settings?.startsUnfinished, initial: true) { _, on in home.first = on == true ? .unfinished : .all }
        .onChange(of: nav.tab) { home.stop() }
        .onChange(of: nav.turns) { if nav.tab == .downloads { withAnimation(Moves.change(calm)) { home.toBeginning() } } }
        .task(id: phase) {
            guard phase == .active else { return }
            Clipboard.shared.look(store.settings)
            await home.look(for: store)
        }
        .task {
            for await event in store.events() {
                switch event {
                case .completed, .itemsRemoved: await home.look(for: store)
                default: break
                }
            }
        }
    }

    /// Not under a finger that picks: the list below the prism would go up or down with it.
    private func follow() {
        guard !home.sweeping else { return }
        withAnimation(Moves.change(calm)) {
            stage.follow(store.beams, calm: calm) { store.item($0)?.status == .completed }
        }
    }

    private var hero: some View {
        DownloadsHero(stage: stage, visible: shown && !away, picked: home.picking ? home.picked : nil) {
            if home.picking { home.toggle($0.id) } else { nav.show(item: $0.id) }
        }
    }

    private func list(top: Bool) -> some View {
        HomeList(top: top, stage: stage, away: $away, job: $job) { hero }
    }

    @ViewBuilder private var bottom: some View {
        if home.picking, nav.paths[.downloads]?.isEmpty != false {
            // Over the app's bar, which stays.
            PickedBar(job: $job).padding(.bottom, OverBar.place(room, nav) + 14).transition(Moves.from(.bottom, calm))
        }
    }
}

/// The name of the screen, search and Settings. When the prism is out of sight, what runs takes the
/// place of the name.
struct HomeHeader: View {
    let folded: Bool
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Home.self) private var home
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @Environment(\.isShown) private var shown

    var body: some View {
        if folded, !store.beams.isEmpty { running } else { ScreenHeader(t("Downloads")) { buttons } }
    }

    private var running: some View {
        let a = store.activity(shown)
        return HStack(spacing: 10) {
            PrismMark(size: 28, white: theme.dark)
            VStack(alignment: .leading, spacing: 0) {
                Text(Format.speed(a.speed)).type(.strong, digits: true).contentTransition(.numericText())
                Text(Format.line(t("{count} downloads", ["count": a.downloading]), store.link.title)).type(.caption).foregroundStyle(theme.text2)
            }
            .lineLimit(1)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            GlassGroup { HStack(spacing: 8) { buttons } }
        }
        .frame(minHeight: 44)
    }

    @ViewBuilder private var buttons: some View {
        HStack(spacing: 8) {
            if !store.listed.isEmpty {
                IconButton("search", t("Search")) { home.openAll(nav, search: true) }.accessibilityIdentifier("search")
            }
            if room.kind == .narrow {
                IconButton("settings", t("Settings")) { nav.go(.settings) }.accessibilityIdentifier("settings")
            }
        }
    }
}

/// The three ways to begin; only while the list is empty.
struct Beginnings: View {
    @Environment(Navigation.self) private var nav
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeader(t("How to begin"))
            Card(padding: 0) {
                VStack(spacing: 0) {
                    // Only said: it is done in the other app.
                    ListRow(t("Share to Prism"), detail: t("In any app, tap Share and choose Prism."), icon: "share-up", tint: theme.type("type-image")) { EmptyView() }
                        .padding(.horizontal, 16).padding(.vertical, 4)
                    InsetLine().padding(.horizontal, 16)
                    way(t("Paste a link"), t("A file, a video or a torrent"), "link", "type-video") { nav.sheet = .add(nav.draft) }
                        .accessibilityIdentifier("begin.link")
                    InsetLine().padding(.horizontal, 16)
                    way(t("Prism Browser"), t("Browse the web and download what a page plays."), "globe", "type-document") { nav.go(.browser) }
                        .accessibilityIdentifier("begin.browser")
                }
            }
        }
    }

    private func way(_ title: String, _ text: String, _ icon: String, _ tint: String, _ action: @escaping () -> Void) -> some View {
        ListRow(title, detail: text, icon: icon, tint: theme.type(tint), action: action).padding(.horizontal, 16).padding(.vertical, 4)
    }
}
