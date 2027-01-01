import PrismCore
import PrismShared
import SwiftUI

/// The first start: what Prism does, how to share into it, and how it should look. Every step can
/// be skipped, and nothing is asked for: permissions come when something needs them.
struct OnboardingScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.dismiss) private var dismiss
    @SceneStorage("welcome.step") private var step = 0
    /// The next step comes from the right, an earlier one from the left.
    @State private var back = false

    private static let steps = 3

    var body: some View {
        ZStack {
            Backdrop()
            VStack(spacing: 0) {
                HStack {
                    Spacer(minLength: 0)
                    ActionButton(t("Skip"), kind: .ghost, small: true) { await finish() }.accessibilityIdentifier("welcome.skip")
                }
                .padding(.horizontal, 16)
                .frame(minHeight: 52)
                ZStack {
                    ScrollView {
                        SwiftUI.Group {
                            switch step {
                            case 0: Skills()
                            case 1: Sharing()
                            default: Yours()
                            }
                        }
                        .frame(maxWidth: 460)
                        .frame(maxWidth: .infinity)
                        .padding(.bottom, 24)
                    }
                    .scrollBounceBehavior(.basedOnSize)
                    .id(step)
                    .transition(calm ? .opacity : .asymmetric(insertion: .move(edge: back ? .leading : .trailing), removal: .move(edge: back ? .trailing : .leading)).combined(with: .opacity))
                }
                .contentShape(Rectangle())
                .simultaneousGesture(DragGesture(minimumDistance: 30).onEnded { drag in
                    let x = drag.predictedEndTranslation.width
                    guard abs(x) > 120, abs(x) > abs(drag.translation.height) * 2 else { return }
                    go(step + (x < 0 ? 1 : -1))
                })
                VStack(spacing: 18) {
                    dots
                    ActionButton(step == Self.steps - 1 ? t("Get started") : t("Continue"), wide: true) {
                        if step == Self.steps - 1 { await finish() } else { go(step + 1) }
                    }
                    .accessibilityIdentifier("welcome.next")
                }
                .frame(maxWidth: 460)
                .padding(.horizontal, 20)
                .padding(.top, 8)
                .padding(.bottom, 16)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("welcome")
    }

    private var dots: some View {
        HStack(spacing: 7) {
            ForEach(0..<Self.steps, id: \.self) { i in
                Capsule().fill(i == step ? theme.solid : theme.borderStrong).frame(width: i == step ? 22 : 7, height: 7)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(t("Step {step} of {count}", ["step": step + 1, "count": Self.steps]))
    }

    private func go(_ to: Int) {
        guard (0..<Self.steps).contains(to), to != step else { return }
        back = to < step
        withAnimation(Moves.change(calm)) { step = to }
    }

    private func finish() async {
        await actions.attempt { try await store.set("onboardingDone", true) }
        dismiss()
        step = 0
    }
}

/// The prism lights up: one beam after another, each ends under something Prism can do.
private struct Skills: View {
    private struct Skill {
        var icon: String
        var title: String
        var detail: String
    }

    private static let all = [
        Skill(icon: "video", title: tk("Videos and music"), detail: tk("From the web, in the quality you pick")),
        Skill(icon: "download", title: tk("Files of any size"), detail: tk("Fast, and they go on after a lost connection")),
        Skill(icon: "torrent", title: tk("Torrents and magnet links"), detail: tk("Pick only the files you want")),
        Skill(icon: "send", title: tk("Files between devices"), detail: tk("Prism Send, straight over your Wi-Fi")),
    ]

    @State private var lit = 0
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        let beams = (0..<lit).map { HeroBeam(id: "\($0)", ray: $0, fraction: 1, speed: 6_000_000) }
        let text = HeroText(title: t("Welcome to Prism"), hint: t("Everything you download, in one place."), spoken: t("Welcome to Prism") + ". " + t("Everything you download, in one place."))
        ZStack(alignment: .top) {
            // The place of all four from the beginning, so nothing jumps.
            Hero(beams: (0..<Self.all.count).map { HeroBeam(id: "\($0)", ray: $0, fraction: 1, speed: 0) }, text: { text }) { row($0) }.hidden().accessibilityHidden(true)
            Hero(beams: beams, text: { text }) { row($0) }
        }
        .padding(.top, 24)
        .task {
            if calm { return lit = Self.all.count }
            try? await Task.sleep(for: .milliseconds(250))
            while lit < Self.all.count, !Task.isCancelled {
                withAnimation(Moves.change(calm)) { lit += 1 }
                try? await Task.sleep(for: .milliseconds(170))
            }
        }
    }

    private func row(_ beam: HeroBeam) -> some View {
        let s = Self.all[beam.ray]
        return HStack(spacing: 12) {
            Icon(s.icon, size: 24).foregroundStyle(theme.ray(beam.ray))
            VStack(alignment: .leading, spacing: 1) {
                Text(t(key: s.title)).type(.strong)
                Text(t(key: s.detail)).type(.caption).foregroundStyle(theme.text2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct Sharing: View {
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            ShareDemo().padding(.top, 8)
            Lead(title: t("Share to Prism"), text: t("In any app tap Share and pick Prism. Links, videos and torrents start downloading, and you stay where you were."))
            Text(t("You can also paste a link with the plus button, or open the page in Prism Browser.")).type(.caption).foregroundStyle(theme.text3)
                .multilineTextAlignment(.center).padding(.top, 12)
        }
        .padding(.horizontal, 20)
    }
}

private struct Lead: View {
    let title: String
    let text: String
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 8) {
            Text(title).type(.title).accessibilityAddTraits(.isHeader)
            Text(text).type(.body).foregroundStyle(theme.text2)
        }
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.top, 24)
    }
}

/// The same rows as in Settings: a tap changes the whole app at once.
private struct Yours: View {
    private static let paths = ["appearance.theme", "appearance.accent", "general.language"]
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            Icon("sun", size: 34, grows: false).foregroundStyle(theme.accent).frame(width: 72, height: 72)
                .background(theme.selected, in: RoundedRectangle(cornerRadius: 22, style: .continuous)).padding(.top, 16)
            Lead(title: t("Make it yours"), text: t("Everything changes right away. You can come back to it in Settings."))
            Loading(id: 0) { try await SettingsDesk.shared.read(store) } content: { sections in
                let all = sections.flatMap(\.groups).flatMap(\.rows)
                let rows = Self.paths.compactMap { path in all.first { $0.path == path } }
                SettingCard(rows: rows, values: SettingsDesk.shared.values(store.settings))
            }
            .padding(.top, 24)
        }
        .padding(.horizontal, 20)
    }
}
