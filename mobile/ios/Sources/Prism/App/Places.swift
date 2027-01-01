import PrismCore
import PrismShared
import SwiftUI

// What each place in `Navigation` shows. A new screen gets a case there and a line here.

/// A screen pushed over the first one of a tab. It has the system's bar with its title and the
/// way back.
struct RouteView: View {
    let route: Navigation.Route

    var body: some View {
        switch route {
        case .settings(let part): SettingsPart(id: part)
        case .screen(let id): SettingsExtraScreen(id: id)
        case .tube: TubeScreen()
        case .downloads(let search): AllDownloads(search: search)
        case .files(let kind): FilesOfKind(id: kind)
        }
    }
}

/// One sheet for the whole app; only what is in it changes. With a sheet for each content the
/// closing of the old one could take the new one's state with it, and nothing closed it then.
struct SheetHost: View {
    @Environment(Navigation.self) private var nav
    /// It stays while the sheet slides away.
    @State private var last: Navigation.Sheet?

    var body: some View {
        ZStack {
            if let sheet = nav.sheet ?? last { SheetView(sheet: sheet).id(sheet.id) }
        }
        .onChange(of: nav.sheet?.id, initial: true) { if let now = nav.sheet { last = now } }
    }
}

struct SheetView: View {
    let sheet: Navigation.Sheet

    var body: some View {
        SwiftUI.Group {
            switch sheet {
            case .add: AddPanel()
            case .ask(let ask, _): AskPanel(ask: ask)
            case .item(let id): ItemPanel(id: id).staysInList(id)
            }
        }
        .transformEnvironment(\.room) { $0.bar = 0 }
    }
}

struct CoverView: View {
    let cover: Navigation.Cover

    var body: some View {
        SwiftUI.Group {
            switch cover {
            case .onboarding: OnboardingScreen()
            case .intro(let tab): if let intro = TabIntro.of(tab) { IntroScreen(intro: intro) }
            case .player(let id): PlayerScreen(id: id).staysInList(id)
            }
        }
        .overlay(alignment: .bottom) { NoticeBar().padding(.bottom, 16) }
    }
}

extension View {
    /// For a screen about one download: while it is open the download stays in the list, also with
    /// "Remove finished downloads from the list right away".
    func staysInList(_ id: String) -> some View { modifier(StaysInList(id: id)) }
}

private struct StaysInList: ViewModifier {
    let id: String
    @Environment(PrismStore.self) private var store

    func body(content: Content) -> some View {
        content
            .onAppear { store.shown(id, true) }
            .onDisappear { store.shown(id, false) }
            .onChange(of: id) { old, new in
                store.shown(old, false)
                store.shown(new, true)
            }
    }
}
