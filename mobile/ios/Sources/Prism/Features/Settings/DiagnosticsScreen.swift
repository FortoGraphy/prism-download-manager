import PrismCore
import PrismShared
import SwiftUI
import UIKit
import UserNotifications

/// Versions, tools, the background, what went wrong and the end of the log. Nothing leaves the
/// phone by itself.
struct DiagnosticsScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @State private var again = 0
    /// Told later than the rest: right after the start the tools don't know their versions yet.
    @State private var tools: Diagnostics?
    @State private var made: SettingJobs.Made?
    @State private var reports = false
    @State private var ask: Confirmation?
    @State private var log = false
    @State private var open: Set<Int> = []

    private struct State_: Sendable {
        var facts: Diagnostics
        var log: [String]
        var phone: [Line]
    }

    private struct Line: Sendable, Identifiable {
        var name: String
        var value: String
        var bad = false
        var id: String { name }
    }

    var body: some View {
        SettingsFrame {
            Text(t("Version, errors and a log you can share. Nothing leaves the device by itself.")).type(.body).foregroundStyle(theme.text2)
            Loading(id: again) {
                guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
                let facts = try await core.diagnostics()
                tools = facts
                return State_(facts: facts, log: await core.logTail(lines: 200), phone: await Self.phone(store.settings))
            } content: { s in
                buttons(s)
                SettingTitle(t("Versions"))
                table([
                    Line(name: "Prism", value: s.facts.appVersion), Line(name: t("Core"), value: s.facts.coreVersion), Line(name: t("System"), value: UIDevice.current.systemName + " " + UIDevice.current.systemVersion),
                    Line(name: t("Device"), value: s.facts.device),
                ])
                SettingTitle(t("Tools"))
                let d = tools ?? s.facts
                table([
                    Line(name: "yt-dlp", value: ToolText.of(d.ytdlp, known: d.toolsKnown), bad: d.ytdlp == nil && d.toolsKnown),
                    Line(name: "ffmpeg", value: ToolText.of(d.ffmpeg, known: d.toolsKnown), bad: d.ffmpeg == nil && d.toolsKnown),
                ])
                .task(id: d.toolsKnown) {
                    while !Task.isCancelled, tools?.toolsKnown == false {
                        try? await Task.sleep(for: ToolText.wait)
                        guard !Task.isCancelled, let new = try? await store.core?.diagnostics() else { return }
                        tools = new
                    }
                }
                SettingTitle(t("In the background"))
                table(s.phone)
                SettingTitle(t("Last problems"))
                problems(s.facts.problems)
                SectionHeader(t("Log")) { Text(Format.bytes(s.facts.logBytes)).type(.caption, digits: true).foregroundStyle(theme.text2) }
                tail(s.log)
            }
        }
        .refreshable { again += 1 }
        .confirmation($ask)
        .sheet(item: $made) { MadePanel(made: $0) }
        .sheet(isPresented: $reports) { ReportPanel() }
    }

    private func buttons(_ s: State_) -> some View {
        FlowRow {
            ActionButton(t("Report a problem"), icon: "external", kind: .secondary, small: true) { reports = true }.accessibilityIdentifier("diagnostics.report")
            ActionButton(t("Save or share…"), icon: "share-up", kind: .secondary, small: true) {
                await actions.attempt {
                    guard let core = store.core else { return }
                    let path = try await core.diagnosticsFile()
                    made = .init(title: t("The report is ready"), text: t("It has no passwords, but names of downloads and sites can be in it."), url: URL(fileURLWithPath: path))
                }
            }
            ActionButton(t("Clear log"), icon: "trash", kind: .danger, small: true) {
                if await actions.attempt({ try await store.run { $0.clearLog() } }) { actions.notices.say(t("The log is empty now")) }
                again += 1
            }
        }
        .padding(.top, 14)
    }

    private func table(_ lines: [Line]) -> some View {
        Card(padding: 0) {
            VStack(spacing: 0) {
                ForEach(lines) { l in
                    if l.id != lines.first?.id { SettingRule() }
                    SettingLine(title: l.name) { Text(l.value).type(.label, digits: true).foregroundStyle(l.bad ? theme.warning : theme.text2).multilineTextAlignment(.trailing).selectable() }
                        .padding(.horizontal, 16)
                        .accessibilityElement(children: .combine)
                }
            }
        }
    }

    @ViewBuilder private func problems(_ all: [PrismCore.Problem]) -> some View {
        Card(padding: all.isEmpty ? 16 : 0) {
            if all.isEmpty {
                HStack(spacing: 12) {
                    Icon("check", size: 20).foregroundStyle(theme.success)
                    Text(t("No problems")).type(.body)
                }
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(all.prefix(30).enumerated()), id: \.offset) { i, p in
                        if i > 0 { SettingRule() }
                        Button { if open.remove(i) == nil { open.insert(i) } } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(alignment: .top, spacing: 10) {
                                    Icon(p.kind == "crash" ? "x-circle" : "warning", size: 18).foregroundStyle(p.kind == "crash" ? theme.danger : theme.warning)
                                    Text(t(key: p.text)).type(.body).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                                }
                                Text(Format.line(Format.date(p.at), Self.kind(p.kind))).type(.caption).foregroundStyle(theme.text2).padding(.leading, 28)
                                if open.contains(i), let d = p.detail, !d.isEmpty { Text(d).type(.mono).foregroundStyle(theme.text2).multilineTextAlignment(.leading).padding(.leading, 28) }
                            }
                            .padding(.horizontal, 16)
                            .padding(.vertical, 11)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(PressStyle(scale: 0.99))
                        .accessibilityHint(p.detail == nil || open.contains(i) ? "" : t("Details"))
                    }
                }
            }
        }
    }

    private static func kind(_ kind: String) -> String {
        switch kind {
        case "download": t("Download")
        case "crash": t("Prism ended unexpectedly")
        default: "Prism"
        }
    }

    @ViewBuilder private func tail(_ lines: [String]) -> some View {
        Card(padding: 12) {
            if lines.isEmpty {
                Text(t("The log is empty.")).type(.body).foregroundStyle(theme.text2)
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    // The newest last, as in the file; a few lines until somebody wants more.
                    Text(lines.suffix(log ? 200 : 12).joined(separator: "\n")).type(.mono).foregroundStyle(theme.text2).frame(maxWidth: .infinity, alignment: .leading).selectable()
                    if lines.count > 12 { ActionButton(log ? t("Fewer lines") : t("More lines"), kind: .ghost, small: true) { log.toggle() } }
                }
            }
        }
    }

    /// What the system lets Prism do when it isn't on the screen.
    private static func phone(_ settings: AppSettings?) async -> [Line] {
        let refresh = UIApplication.shared.backgroundRefreshStatus
        let notifications = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
        let mode = switch settings?.mobile.background.mode ?? .auto {
        case .auto: t("Automatic")
        case .system: t("Always through the system")
        case .appOnly: t("Only while Prism is open")
        }
        #if PRISM_STORE
        let keep: [Line] = []
        #else
        let keep = [Line(name: t("Keep going with the screen off"), value: settings?.mobile.background.keepAwake == true ? t("On") : t("Off"))]
        #endif
        return [
            Line(name: t("Background downloads"), value: mode),
        ] + keep + [
            Line(name: t("Background App Refresh"), value: refresh == .available ? t("Allowed") : t("Off in the system"), bad: refresh != .available),
            Line(name: t("Longer work in the background"), value: Background.permitted ? t("Allowed") : t("Not in this signature"), bad: !Background.permitted),
            Line(
                name: t("Notifications"), value: notifications == .authorized || notifications == .provisional ? t("Allowed") : notifications == .denied ? t("Off in the system") : t("Not asked yet"),
                bad: notifications == .denied
            ),
            Line(name: t("Sharing from other apps"), value: AppGroup.url != nil ? t("Works") : t("Not in this signature"), bad: AppGroup.url == nil),
            Line(name: t("Low Power Mode"), value: ProcessInfo.processInfo.isLowPowerModeEnabled ? t("On") : t("Off")),
        ]
    }
}
