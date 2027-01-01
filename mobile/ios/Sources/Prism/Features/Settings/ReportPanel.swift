import PrismCore
import PrismShared
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// "Report a problem": the form on GitHub, with the phone, the system and Prism's version already in it.
/// What Prism wrote down about itself is offered beside it, and goes there only when the user attaches it.
struct ReportPanel: View {
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(Notices.self) private var notices
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme
    @State private var file: URL?
    @State private var saving = false
    @State private var saved = false

    var body: some View {
        Panel(t("Report a problem")) {
            Text(t("Tell us in a form on GitHub what happened. Everybody can read it there, and you need a free account.")).type(.body)
            Card(padding: 14) {
                VStack(alignment: .leading, spacing: 10) {
                    Text(t("A report from Prism helps to find the cause. Save it and attach it to the form.")).type(.body).frame(maxWidth: .infinity, alignment: .leading)
                    Text(t("It has no passwords, but names of downloads and sites can be in it.")).type(.caption).foregroundStyle(theme.text2)
                    ActionButton(saved ? t("Saved") : t("Save to Files"), icon: saved ? "check" : "folder", kind: .secondary, small: true) { await save() }
                        .accessibilityIdentifier("report.save")
                }
            }
        } footer: {
            ActionButton(t("Open the form"), icon: "external", wide: true) {
                guard let core = store.core, let url = URL(string: core.reportLink()) else { return }
                // Outside of Prism: that is where people are signed in.
                await UIApplication.shared.open(url)
                dismiss.forSure()
            }
            .accessibilityIdentifier("report.open")
        }
        .fileExporter(isPresented: $saving, document: file.map { OneFile(url: $0) }, contentType: UTType(filenameExtension: file?.pathExtension ?? "") ?? .data, defaultFilename: file?.lastPathComponent) {
            switch $0 {
            case .success: saved = true
            case .failure(let error): notices.fail(Problem(tk("The file couldn't be saved."), detail: String(describing: error)))
            }
        }
    }

    private func save() async {
        await actions.attempt {
            file = URL(fileURLWithPath: try await store.ready().diagnosticsFile())
            saving = true
        }
    }
}

/// The way to it in About.
struct ReportRow: View {
    @State private var open = false
    @Environment(\.theme) private var theme

    var body: some View {
        Card(padding: 0) {
            Button { open = true } label: {
                SettingLine(title: t("Report a problem"), hint: nil) { Icon("external", size: 19).foregroundStyle(theme.text3) }.contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .padding(.horizontal, 16).padding(.vertical, 9)
        }
        .accessibilityIdentifier("settings.report")
        .sheet(isPresented: $open) { ReportPanel() }
    }
}
