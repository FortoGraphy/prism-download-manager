import PrismCore
import PrismShared
import SwiftUI

/// Settings, drawn from the core's schema. On a phone the parts are a list and each opens on its
/// own screen; in a wide window the open part stands beside the list.
struct SettingsScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @SceneStorage("settings.search") private var search = ""
    @SceneStorage("settings.part") private var picked = ""

    var body: some View {
        if room.kind == .wide {
            HStack(spacing: 0) {
                list(beside: true).frame(width: min(360, max(300, (room.size.width - 220) * 0.38)))
                Rectangle().fill(theme.divider).frame(width: 1).ignoresSafeArea()
                SettingsPart(id: shown, beside: true).frame(maxWidth: .infinity)
            }
        } else {
            list(beside: false)
        }
    }

    private func list(beside: Bool) -> some View {
        Screen {
            ScreenHeader(t("Settings"), back: room.kind == .narrow ? { nav.leaveSettings() } : nil, small: room.kind == .narrow) { EmptyView() }
        } content: {
            Loading(id: 0) { try await SettingsDesk.shared.read(store) } content: { sections in
                SearchField(t("Search settings"), text: $search).padding(.bottom, 16).accessibilityIdentifier("settings.search")
                if SettingsSearch.plain(search).allSatisfy(\.isWhitespace) {
                    parts(sections, beside: beside)
                } else {
                    Hits(sections: sections, text: search)
                }
            }
        }
        .settingJobs()
        // The first screen of a tab has nothing under it, but the finger does the same as the arrow.
        .overlay(alignment: .leading) { if room.kind == .narrow { EdgeSwipe { nav.leaveSettings() } } }
    }

    @ViewBuilder private func parts(_ sections: [SettingsSection], beside: Bool) -> some View {
        let values = SettingsDesk.shared.values(store.settings)
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(Self.blocks(sections).enumerated()), id: \.offset) { i, block in
                if let name = block.first?.block, !name.isEmpty { SettingTitle(t(key: name)) } else if i > 0 { Color.clear.frame(height: 24) }
                Card(padding: 0) {
                    VStack(spacing: 0) {
                        ForEach(block, id: \.id) { part in
                            if part.id != block.first?.id { Hairline().padding(.leading, 70).padding(.trailing, 16) }
                            PartRow(part: part, value: Self.now(part, values), on: beside && part.id == shown, arrow: !beside) {
                                if beside { picked = part.id } else { nav.push(.settings(part.id)) }
                            }
                        }
                    }
                    .padding(.vertical, 6)
                }
            }
        }
        Text("Prism \(AppFiles.shownVersion)").type(.caption).foregroundStyle(theme.text3).frame(maxWidth: .infinity).padding(.top, 24)
    }

    /// The part beside the list in a wide window.
    private var shown: String { picked.isEmpty ? "appearance" : picked }

    /// The schema says where a new block of parts begins.
    static func blocks(_ sections: [SettingsSection]) -> [[SettingsSection]] {
        sections.reduce(into: []) { out, s in
            if s.startsBlock || out.isEmpty { out.append([s]) } else { out[out.count - 1].append(s) }
        }
    }

    /// What a part with one main value is set to, so nobody has to open it to see.
    static func now(_ part: SettingsSection, _ values: Values) -> String? {
        func choice(_ path: String) -> String? {
            guard let row = part.groups.flatMap(\.rows).first(where: { $0.path == path }) else { return nil }
            switch row.kind {
            case .segments(let all), .choices(let all): return all.first { values.has(path, $0.value) }?.name
            default: return nil
            }
        }
        return switch part.id {
        case "appearance": choice("appearance.theme")
        case "general": values.text("general.language").isEmpty ? nil : choice("general.language")
        case "speed": values.flag("downloads.speedLimiterEnabled") ? SettingText.rate(values.number("downloads.speedLimit")) : t("No limit")
        case "mobile": values.text("mobile.network.policy") == "ask" ? t("Ask") : choice("mobile.network.policy")
        default: nil
        }
    }
}

/// The name over a card of settings.
struct SettingTitle: View {
    let text: String
    init(_ text: String) { self.text = text }
    @Environment(\.theme) private var theme

    var body: some View {
        Text(text).type(.label, top: 26).fontWeight(.semibold).foregroundStyle(theme.text2)
            .padding(.horizontal, 4).padding(.top, 24).padding(.bottom, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityAddTraits(.isHeader)
    }
}

/// Each part has a colour by what it is about, so the eye finds it; grey is only about the app.
enum PartLook {
    /// Prism Browser is a globe everywhere; the schema still calls it "browser".
    static func icon(_ part: SettingsSection) -> String { part.id == "prismBrowser" ? "globe" : part.icon }

    static func color(_ part: String, _ theme: Theme) -> Color {
        switch part {
        case "appearance": theme.accent
        case "sounds", "prismTube": theme.spectrum(8)
        case "downloads", "statistics": theme.spectrum(3)
        case "video": theme.spectrum(1)
        case "torrents", "send": theme.spectrum(5)
        case "speed", "storage": theme.spectrum(7)
        case "mobile", "backup": theme.spectrum(6)
        case "connection": theme.spectrum(4)
        case "prismBrowser": theme.spectrum(2)
        default: theme.text2
        }
    }
}

private struct PartRow: View {
    let part: SettingsSection
    let value: String?
    let on: Bool
    let arrow: Bool
    let action: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        Button(action: action) {
            HStack(spacing: 14) {
                IconTile(PartLook.icon(part), tint: PartLook.color(part.id, theme), side: 40)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        Text(t(key: part.title)).type(.strong).frame(maxWidth: .infinity, alignment: .leading)
                        if !size.isAccessibilitySize, let value { Text(value).type(.label, digits: true).foregroundStyle(theme.text2).lineLimit(1).fixedSize() }
                    }
                    // Its own line under both, so a long value never squeezes it.
                    if !part.hint.isEmpty { Text(t(key: part.hint)).type(.caption).foregroundStyle(theme.text2) }
                    if size.isAccessibilitySize, let value { Text(value).type(.caption, digits: true).foregroundStyle(theme.accent) }
                }
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
                if arrow { Chevron() }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(minHeight: 60)
            .background(on ? theme.selected : .clear, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .padding(.horizontal, 6)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("settings.\(part.id)")
    }
}

/// What the search has found: the rows themselves, so they can be changed right here.
private struct Hits: View {
    let sections: [SettingsSection]
    let text: String
    @Environment(PrismStore.self) private var store

    var body: some View {
        let values = SettingsDesk.shared.values(store.settings)
        let hits = SettingsSearch(sections: sections).find(text).compactMap { hit -> SettingsSearch.Hit? in
            let rows = hit.rows.filter { values.shows($0) }
            return rows.isEmpty ? nil : SettingsSearch.Hit(section: hit.section, rows: rows)
        }
        if hits.isEmpty {
            EmptyState(t("Nothing found"), text: t("Try another word. The search looks at names and explanations."))
        } else {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(hits) { hit in
                    SettingTitle(t(key: hit.section.title))
                    SettingCard(rows: hit.rows, values: values)
                }
            }
        }
    }
}

/// The name of a page over its content where no system bar has it: beside the list in a wide window,
/// and when it is too long for that bar.
extension EnvironmentValues {
    @Entry var paneTitle: String? = nil
    /// It was pushed over another page: the way back stands beside its name.
    @Entry var paneBack: Bool = false
}

/// The frame of every page of Settings.
struct SettingsFrame<Content: View>: View {
    @ViewBuilder let content: () -> Content
    @Environment(\.paneTitle) private var title
    @Environment(\.paneBack) private var back

    var body: some View {
        Screen {
            if let title {
                if back { PageHeader(title) } else { ScreenHeader(title) }
            }
        } content: { content() }
    }
}

/// One part of Settings. A part that is only a door to a screen shows that screen at once, and so
/// does a link to a screen's own name.
struct SettingsPart: View {
    /// Its name stands above it here; pushed on a phone it is in the system's bar.
    var beside = false
    private let id: String
    @Environment(PrismStore.self) private var store
    @Environment(\.paneTitle) private var own

    /// What a page of Settings is called, before it is there.
    static func name(of route: Navigation.Route) -> String? {
        switch route {
        case .settings(let given):
            let id = names[given] ?? given
            let sections = SettingsDesk.shared.sections
            if let door = door(id, sections) { return SettingScreen(rawValue: door)?.title }
            return sections.first { $0.id == id }.map { t(key: $0.title) }
        case .screen(let id): return SettingScreen(rawValue: id)?.title
        case .tube, .downloads, .files: return nil
        }
    }

    init(id: String, beside: Bool = false) {
        self.id = Self.names[id] ?? id
        self.beside = beside
    }

    /// Older links, notices and other parts of the app call some of them by another name.
    private static let names = [
        "network": "mobile", "proxy": "connection", "capture": "prismBrowser", "browser": "prismBrowser", "tube": "prismTube", "player": "prismTube",
        "notifications": "sounds",
    ]

    var body: some View {
        let part = SettingsDesk.shared.sections.first { $0.id == id }
        let title = part.map { t(key: $0.title) } ?? ""
        SwiftUI.Group {
            if let door = Self.door(id, SettingsDesk.shared.sections) {
                SettingsExtraScreen(id: door)
            } else {
                SettingsFrame {
                    Loading(id: id) { try await SettingsDesk.shared.read(store).first { $0.id == id } } content: { part in
                        if let part {
                            Groups(part: part)
                        } else {
                            EmptyState(t("This part of Settings isn't here."))
                        }
                    }
                }
                .settingJobs()
                .navigationTitle(beside || own != nil ? "" : title)
            }
        }
        .environment(\.paneTitle, beside ? title : own)
        .id(id)
    }

    /// The screen this name leads to, when it isn't a part with rows of its own.
    static func door(_ id: String, _ sections: [SettingsSection]) -> String? {
        guard let part = sections.first(where: { $0.id == id }) else { return sections.isEmpty ? nil : SettingScreen(rawValue: id)?.rawValue }
        let rows = part.groups.flatMap(\.rows)
        guard rows.count == 1, case .screen(let screen) = rows[0].kind else { return nil }
        return SettingScreen(rawValue: screen)?.rawValue
    }
}

/// The groups of a part. Rows that depend on another setting come and go without a jump.
private struct Groups: View {
    let part: SettingsSection
    @Environment(PrismStore.self) private var store
    @Environment(\.calm) private var calm

    var body: some View {
        let values = SettingsDesk.shared.values(store.settings)
        VStack(alignment: .leading, spacing: 0) {
            if part.id == "sounds" { NotificationsOff() }
            if part.id == "prismBrowser" { LookOfPages().padding(.top, 6) }
            ForEach(Array(part.groups.enumerated()), id: \.offset) { i, group in
                SettingGroup(section: part.id, group: group, values: values)
                if part.id == "about", i == 0 { ReportRow().padding(.top, 14) }
            }
        }
        .animation(Moves.change(calm), value: part.groups.flatMap(\.rows).filter { values.shows($0) }.map(\.key))
    }
}

/// The system doesn't let Prism send notifications, or was never asked: the switches below then can't
/// do anything.
private struct NotificationsOff: View {
    @Environment(AppModel.self) private var app
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var phase
    @Environment(\.theme) private var theme
    @State private var now = Notifier.Permission.given

    var body: some View {
        ZStack {
            if now == .unasked {
                Card {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack(alignment: .top, spacing: 12) {
                            Icon("bell", size: 21).foregroundStyle(theme.accent)
                            Text(t("Prism can tell you when a download is finished or needs you, also when it isn't open.")).type(.body)
                        }
                        ActionButton(t("Allow notifications"), kind: .secondary, small: true) {
                            await app.notifier.allow()
                            now = await app.notifier.permission
                        }
                        .accessibilityIdentifier("notifications.allow")
                    }
                }
                .padding(.top, 6)
            } else if now == .refused {
                Card {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack(alignment: .top, spacing: 12) {
                            Icon("warning", size: 21).foregroundStyle(theme.warning)
                            Text(t("Notifications from Prism are off in the system's settings.")).type(.body)
                        }
                        ActionButton(t("Open system settings"), icon: "external", kind: .secondary, small: true) {
                            if let url = URL(string: UIApplication.openNotificationSettingsURLString) { openURL(url) }
                        }
                    }
                }
                .padding(.top, 6)
            }
        }
        // Again after a visit to the system's settings.
        .task(id: phase) { now = await app.notifier.permission }
    }
}

/// The screens the schema only names: storage, queues, categories, diagnostics…
struct SettingsExtraScreen: View {
    let id: String
    @Environment(\.paneTitle) private var beside

    var body: some View {
        let screen = SettingScreen(rawValue: id)
        SwiftUI.Group {
            switch screen {
            case .storage: StorageScreen()
            case .queues: QueuesScreen(plans: false)
            case .scheduler: QueuesScreen(plans: true)
            case .categories: CategoriesScreen()
            case .models: ModelsScreen()
            case .statistics: StatisticsScreen()
            case .diagnostics: DiagnosticsScreen()
            case .licences: LicencesScreen()
            case nil: SettingsFrame { EmptyState(t("This part of Settings isn't here.")) }
            }
        }
        .navigationTitle(beside == nil ? screen?.title ?? "" : "")
    }
}
