import Observation
import PrismShared
import SwiftUI
import UIKit

@Observable
@MainActor
final class ShareModel {
    enum Phase {
        case reading, saved, opened, taken, fetching, waiting
        case nothing, late, noGroup, noFile, notSaved
    }

    var phase = Phase.reading
    /// Reading takes long: the other app has to fetch the file first. Then there is a way out.
    var slow = false
    /// How far that is, when the system says it.
    var part: Double?
    var name = ""
    /// What to copy when it couldn't be handed over.
    var text = ""
    var entry: String?
}

/// The small panel over the other app.
struct SharePanel: View {
    let model: ShareModel
    let prefs: SharedPrefs
    let close: () -> Void
    let open: () -> Void
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var shown = false

    var body: some View {
        let theme = prefs.theme(systemDark: scheme == .dark)
        VStack {
            Spacer(minLength: 0)
            card(theme)
                .frame(maxWidth: 520)
                .padding(16)
                .offset(y: shown || reduceMotion ? 0 : 60)
                .opacity(shown ? 1 : 0)
        }
        .frame(maxWidth: .infinity)
        .environment(\.theme, theme)
        .contentShape(Rectangle())
        .onTapGesture(perform: close)
        .onAppear { withAnimation(.easeOut(duration: 0.24)) { shown = true } }
    }

    private func card(_ theme: Theme) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .top, spacing: 14) {
                PrismMark(size: 44, white: theme.dark)
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).type(.headline).foregroundStyle(theme.text)
                    if !model.name.isEmpty {
                        Text(model.name).type(.caption).foregroundStyle(theme.text2).lineLimit(2)
                    }
                    if let hint {
                        Text(hint).type(.caption).foregroundStyle(theme.text2).fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 0)
            }
            .accessibilityElement(children: .combine)
            Beam(phase: model.phase, part: model.part)
            if let action {
                Button(action: action.run) {
                    Text(action.title).type(.button).foregroundStyle(theme.onSolid)
                        .frame(maxWidth: .infinity, minHeight: 50)
                        .background(theme.solid, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                }
                .buttonStyle(.plain)
            }
        }
        .padding(18)
        .background(theme.overlay, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 26, style: .continuous).strokeBorder(theme.border))
        .shadow(color: .black.opacity(0.35), radius: 30, y: 14)
    }

    private var title: String {
        switch model.phase {
        case .reading: t("Adding to Prism…")
        case .saved, .opened: t("Saved to Prism")
        case .taken: t("Added to Prism")
        case .fetching: t("Downloading in the background")
        case .waiting: t("Saved to Prism")
        case .nothing: t("There is no link or file here")
        case .late: t("This is taking too long. Try it again.")
        case .noGroup, .notSaved: t("The link couldn't be handed over")
        case .noFile: t("The file couldn't be handed over")
        }
    }

    private var hint: String? {
        switch model.phase {
        case .reading: model.slow ? t("The other app is still getting the file ready.") : nil
        case .fetching: t("You can go on. Prism adds the file to its list when it's done.")
        case .waiting: t("Open Prism to download it.")
        case .noGroup: t("This copy of Prism was signed without shared storage. Copy the link and paste it in Prism.")
        case .noFile: t("This copy of Prism was signed without shared storage. Choose Save to Files and the Prism folder instead.")
        case .notSaved: t("There may be no free space. Copy the link and paste it in Prism.")
        default: nil
        }
    }

    private var action: (title: String, run: () -> Void)? {
        switch model.phase {
        case .reading: model.slow ? (t("Cancel"), close) : nil
        case .waiting: (t("Open Prism"), open)
        case .nothing, .late, .noFile: (t("Close"), close)
        case .noGroup, .notSaved:
            model.text.isEmpty ? (t("Close"), close) : (t("Copy link"), { UIPasteboard.general.string = model.text; close() })
        default: nil
        }
    }
}

/// The beam that ends when the link is safe.
private struct Beam: View {
    let phase: ShareModel.Phase
    let part: Double?
    @Environment(\.theme) private var theme

    var body: some View {
        let failed = [.nothing, .late, .noGroup, .noFile, .notSaved].contains(phase)
        GeometryReader { g in
            ZStack(alignment: .leading) {
                Capsule().fill(theme.track)
                Capsule()
                    .fill(failed ? theme.danger : theme.ray(phase == .fetching ? 1 : 2))
                    .frame(width: g.size.width * (phase == .reading ? max(0.3, min(1, part ?? 0)) : 1))
            }
        }
        .frame(height: 5)
        .animation(.easeOut(duration: 0.3), value: phase == .reading)
        .animation(.easeOut(duration: 0.3), value: part)
        .accessibilityHidden(true)
    }
}
