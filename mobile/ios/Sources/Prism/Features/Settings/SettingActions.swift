import PrismCore
import PrismShared
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// A row that does something.
struct ActionRow: View {
    let row: SettingsRow
    let action: SettingAction
    @Environment(SettingJobs.self) private var jobs
    @Environment(\.theme) private var theme

    var body: some View {
        OnceButton { await jobs.run(action) } label: { busy in
            HStack(spacing: 14) {
                SettingName(title: t(key: row.title), hint: row.said).frame(maxWidth: .infinity, alignment: .leading)
                SwiftUI.Group {
                    if busy { ProgressView().controlSize(.small) } else { Icon(action.icon, size: 20) }
                }
                .frame(width: 24)
                .foregroundStyle(action.clears ? theme.danger : theme.accent)
            }
            .foregroundStyle(action.clears ? theme.danger : theme.text)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
    }
}

/// What the buttons of Settings do, with the questions, file windows and results around it. One
/// for each screen of Settings: `.settingJobs()`.
@Observable
final class SettingJobs {
    /// A file made for the user: saved where they want or shared.
    struct Made: Identifiable, Equatable {
        let id = UUID()
        var title: String
        var text: String?
        var url: URL
    }

    enum Import { case list, settings, tube }

    var ask: Confirmation?
    var made: Made?
    var importing: Import?
    var clearing = false
    var exporting = false
    var tube: TubeImport?

    @ObservationIgnored var store: PrismStore?
    @ObservationIgnored var actions: Actions?
    @ObservationIgnored var nav: Navigation?

    func run(_ action: SettingAction) async {
        guard let store, let actions, let nav, let core = store.core else { return }
        switch action {
        case .batteryExemption:
            // iOS has no such exemption; what it has is Background App Refresh in its own settings.
            if let url = URL(string: UIApplication.openSettingsURLString) { await UIApplication.shared.open(url) }
        case .clearBrowsing: clearing = true
        case .clearWatchHistory:
            Cleared.shared.clear(.watched, t("The watch history is empty now"), actions.notices) { try await core.tubeClearHistory() }
        case .clearSearchHistory:
            Cleared.shared.clear(.searches, t("The search history is empty now"), actions.notices) { try await core.tubeClearSearches() }
        case .importTube: importing = .tube
        case .exportTube: exporting = true
        case .exportList:
            await actions.attempt {
                let json = try await core.exportList()
                made = Made(title: t("Your download list is ready"), url: try await Self.write(json, "prism-downloads", "json"))
            }
        case .exportSettings:
            await actions.attempt {
                let json = try await store.run { try $0.exportSettings() }
                made = Made(
                    title: t("Your settings are ready"), text: t("The file contains your saved passwords. Keep it safe."),
                    url: try await Self.write(json, "prism-settings", "json")
                )
            }
        case .importList: importing = .list
        case .importSettings: importing = .settings
        case .welcome:
            TabIntro.again()
            nav.cover = .onboarding
        }
    }

    func exportTube(_ kind: TubeExport) async {
        guard let core = store?.core else { return }
        await actions?.attempt {
            let to = try await Self.place("prism-tube", kind == .opml ? "opml" : "json")
            try await core.tubeExport(kind: kind, path: to.path)
            made = Made(title: t("Your subscriptions are ready"), url: to)
        }
    }

    /// The file the user has chosen.
    func opened(_ result: Result<URL, any Error>, _ what: Import) async {
        guard let store, let actions, let core = store.core else { return }
        guard case .success(let from) = result else {
            if case .failure(let error) = result { actions.notices.fail(error) }
            return
        }
        switch what {
        case .tube:
            await actions.attempt {
                let copy = try await Task.detached(priority: .userInitiated) { try Folders.keep(from) }.value
                defer { try? FileManager.default.removeItem(at: copy.deletingLastPathComponent()) }
                let result = try await core.tubeImport(path: copy.path)
                // Its page only when there is something to read about: what couldn't be brought.
                if result.ignored > 0 { return tube = result }
                let added = result.subscriptionsAdded + result.playlistsAdded + result.historyAdded + result.groupsAdded + result.videosAdded
                actions.notices.say(added == 0 ? t("Everything in this file is already here.") : Format.line(t("Import finished"), result.subscriptionsAdded > 0 ? t("{count} new subscriptions", ["count": Int(result.subscriptionsAdded)]) : nil))
            }
        case .list:
            await actions.attempt {
                let json = try await Self.read(from)
                let count = try await core.importList(json: json)
                actions.notices.say(count == 0 ? t("Everything in this file is already here.") : t("{count} downloads added", ["count": count]))
            }
        case .settings:
            var json = ""
            guard await actions.attempt({ json = try await Self.read(from) }) else { return }
            // The file was chosen for this, so nothing is asked; the settings from before can come back.
            var before = ""
            guard await actions.attempt({
                before = try await store.run { try $0.exportSettings() }
                _ = try await core.importSettings(json: json)
            }) else { return }
            actions.notices.undo(t("Settings imported"), icon: "check") { [before] in
                if await actions.attempt({ _ = try await core.importSettings(json: before) }) { actions.notices.say(t("Your settings are back")) }
            }
        }
    }

    // ----- files

    private nonisolated static func read(_ url: URL) async throws -> String {
        try await Task.detached(priority: .userInitiated) {
            let open = url.startAccessingSecurityScopedResource()
            defer { if open { url.stopAccessingSecurityScopedResource() } }
            // A list of a hundred thousand downloads is about 60 MB; this isn't a film.
            guard try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0 <= 200 << 20 else { throw Problem(tk("This isn't a file from Prism.")) }
            guard let text = String(data: try Data(contentsOf: url), encoding: .utf8) else { throw Problem(tk("This isn't a file from Prism.")) }
            return text
        }.value
    }

    private nonisolated static func write(_ text: String, _ name: String, _ ext: String) async throws -> URL {
        let to = try await place(name, ext)
        try await Task.detached(priority: .userInitiated) { try Data(text.utf8).write(to: to, options: .atomic) }.value
        return to
    }

    /// In the cache folder; what earlier exports left there goes.
    private nonisolated static func place(_ name: String, _ ext: String) async throws -> URL {
        try await Task.detached(priority: .userInitiated) {
            let folder = Folders.cache.appendingPathComponent("Exports", isDirectory: true)
            try? FileManager.default.removeItem(at: folder)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            let day = Date().formatted(Date.ISO8601FormatStyle(timeZone: .current).year().month().day())
            return folder.appendingPathComponent("\(name)-\(day).\(ext)")
        }.value
    }
}

extension View {
    func settingJobs() -> some View { modifier(JobsModifier()) }
}

private struct JobsModifier: ViewModifier {
    @State private var jobs = SettingJobs()
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(Navigation.self) private var nav

    func body(content: Content) -> some View {
        @Bindable var jobs = jobs
        let what = jobs.importing
        content
            .environment(jobs)
            .onAppear { (jobs.store, jobs.actions, jobs.nav) = (store, actions, nav) }
            .confirmation($jobs.ask)
            // One window for all files: two of them on one view don't work.
            .fileImporter(
                isPresented: Binding { jobs.importing != nil } set: { if !$0 { jobs.importing = nil } },
                allowedContentTypes: what == .tube ? [.json, .commaSeparatedText, .xml, .zip, .plainText, .data] : [.json, .plainText]
            ) { result in
                if let what { Task { await jobs.opened(result, what) } }
            }
            .sheet(item: $jobs.made) { MadePanel(made: $0) }
            .sheet(isPresented: $jobs.clearing) { ClearBrowsingPanel() }
            .sheet(isPresented: $jobs.exporting) { ExportTubePanel(jobs: jobs) }
            .sheet(item: Binding { jobs.tube.map(TubeResult.init) } set: { if $0 == nil { jobs.tube = nil } }) { TubeImportPanel(result: $0.result) }
    }

    private struct TubeResult: Identifiable {
        let result: TubeImport
        var id: String { "result" }
    }
}

/// A file Prism has made: save it or share it. Nothing leaves the phone by itself.
struct MadePanel: View {
    let made: SettingJobs.Made
    @State private var saving = false
    @State private var saved = false
    @Environment(Notices.self) private var notices
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(made.title) {
            if let text = made.text { Text(text).type(.body).foregroundStyle(theme.text2) }
            Card(padding: 12) {
                HStack(spacing: 12) {
                    IconTile("file-document")
                    VStack(alignment: .leading, spacing: 2) {
                        Text(made.url.lastPathComponent).type(.strong).lineLimit(2).truncationMode(.middle)
                        Text(Format.bytes(size)).type(.caption).foregroundStyle(theme.text2)
                    }
                }
                .accessibilityElement(children: .combine)
            }
        } footer: {
            VStack(spacing: 8) {
                ActionButton(saved ? t("Saved") : t("Save to Files"), icon: saved ? "check" : "folder", wide: true) { saving = true }
                ShareLink(item: made.url) {
                    HStack(spacing: 9) {
                        Icon("upload", size: 20)
                        Text(t("Share")).type(.button)
                    }
                    .foregroundStyle(theme.text)
                    .frame(maxWidth: .infinity, minHeight: 50)
                    .background(theme.control, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(theme.borderStrong, lineWidth: 1))
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
            }
        }
        .fileExporter(isPresented: $saving, document: OneFile(url: made.url), contentType: UTType(filenameExtension: made.url.pathExtension) ?? .data, defaultFilename: made.url.lastPathComponent) {
            switch $0 {
            case .success: saved = true
            case .failure(let error): notices.fail(Problem(tk("The file couldn't be saved."), detail: String(describing: error)))
            }
        }
    }

    private var size: UInt64 { (try? made.url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(UInt64.init) ?? 0 }
}

/// A file on the disk as the system's "Save to Files" wants it.
struct OneFile: FileDocument {
    static let readableContentTypes: [UTType] = [.data]
    let url: URL

    init(url: URL) { self.url = url }
    init(configuration _: ReadConfiguration) throws { throw CocoaError(.featureUnsupported) }
    func fileWrapper(configuration _: WriteConfiguration) throws -> FileWrapper { try FileWrapper(url: url, options: []) }
}

private struct ExportTubePanel: View {
    let jobs: SettingJobs
    @State private var making = false
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(t("What to export?")) {
            VStack(spacing: 0) {
                ListRow(t("Everything"), detail: t("Subscriptions, playlists and history, for another device with Prism"), icon: "prism") { Task { await make(.prism) } }
                Hairline()
                ListRow(t("Only subscriptions"), detail: t("An OPML file, for feed readers and other apps"), icon: "upload") { Task { await make(.opml) } }
            }
            .disabled(making)
        }
    }

    private func make(_ kind: TubeExport) async {
        guard !making else { return }
        making = true
        dismiss.forSure()
        await jobs.exportTube(kind)
    }
}

private struct TubeImportPanel: View {
    let result: TubeImport
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        let lines: [(String, UInt32)] = [
            (t("New subscriptions"), result.subscriptionsAdded), (t("Subscriptions you already had"), result.subscriptionsKnown),
            (t("Groups"), result.groupsAdded), (t("Playlists"), result.playlistsAdded), (t("Videos in playlists"), result.videosAdded),
            (t("Watched videos"), result.historyAdded), (t("Lines that couldn't be read"), result.ignored),
        ].filter { $0.1 > 0 }
        Panel(lines.isEmpty ? t("Everything in this file is already here.") : t("Import finished")) {
            if !lines.isEmpty {
                Card(padding: 0) {
                    VStack(spacing: 0) {
                        ForEach(Array(lines.enumerated()), id: \.offset) { i, line in
                            if i > 0 { Hairline() }
                            HStack {
                                Text(line.0).type(.body)
                                Spacer(minLength: 12)
                                Text("\(line.1)").type(.strong, digits: true)
                            }
                            .padding(.horizontal, 16)
                            .frame(minHeight: 46)
                            .accessibilityElement(children: .combine)
                        }
                    }
                }
            }
            if result.lookingUp > 0 {
                Text(t("{count} channels are still being looked up. They appear on their own.", ["count": result.lookingUp])).type(.body).foregroundStyle(theme.text2)
            }
        } footer: {
            ActionButton(t("Done"), wide: true) { dismiss.forSure() }
        }
    }
}
