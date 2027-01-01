import PrismCore
import PrismShared
import SwiftUI

/// Why it doesn't play, over the picture, with what helps: again, converting, another app.
struct TroubleView: View {
    let player: Player
    let trouble: PlayerTrouble
    /// There is little room: no icon and no details.
    var small = false
    @State private var job: String?
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    private var working: MediaJob? { job.flatMap { id in store.mediaJobs.first { $0.id == id } } }

    var body: some View {
        VStack(spacing: small ? 10 : 14) {
            if !small { Icon("warning", size: 34, grows: false).foregroundStyle(theme.warning) }
            if job != nil, working?.runs ?? true { converting } else { sentence }
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 24)
        .frame(maxWidth: 520, maxHeight: .infinity)
        .frame(maxWidth: .infinity)
        .background(.black.opacity(0.72))
        // Closed, here or in Files: back to why it doesn't play. Not when another has begun in its place.
        .onChange(of: working?.id) { old, new in if new == nil, old == job { job = nil } }
        .onChange(of: working?.state) { _, state in
            guard state == .done, let out = working?.output else { return }
            player.converted(to: out)
        }
        .accessibilityElement(children: .contain)
    }

    private var converting: some View {
        VStack(spacing: 12) {
            Text(t("Converting…")).type(.strong)
            HStack(spacing: 4) {
                ProgressBeam(fraction: working?.state == .running ? working?.progress : nil, color: .white).frame(maxWidth: 240)
                if let working { MediaJobCross(job: working).environment(\.theme, theme.night) }
            }
            Text(t("You can leave it. The new file will be in Files.")).type(.caption).opacity(0.8).multilineTextAlignment(.center)
        }
    }

    private var sentence: some View {
        VStack(spacing: small ? 10 : 14) {
            HStack(spacing: 4) {
                Text(working?.problem.map { t($0) } ?? t(trouble.problem.text)).type(.body).multilineTextAlignment(.center).lineLimit(small ? 4 : 8).minimumScaleFactor(0.8)
                // Converting it has failed: closed, that gives way to why it doesn't play.
                if let working, working.state == .failed {
                    OnceButton { await actions.attempt { try await store.dismiss([working.id]) } } label: { _ in Icon("close", size: 18, grows: false).frame(width: 44, height: 44).contentShape(Rectangle()) }
                        .accessibilityLabel(t("Hide: {name}", ["name": working.name]))
                        .accessibilityIdentifier("job.close")
                }
            }
            HStack(spacing: 10) {
                if let path = player.media?.path {
                    if let to = trouble.convert {
                        button(t("Convert to {format}", ["format": to.uppercased()]), "convert") { await convert(path, to) }.accessibilityIdentifier("player.convert")
                    }
                    ShareLink(item: URL(fileURLWithPath: path)) { face(t("Open in…"), "external") }
                } else {
                    button(trouble.problem.fix.button?.title ?? t("Try again"), trouble.problem.fix.button?.icon ?? "retry") {
                        if trouble.problem.fix == .chooseQuality { player.choose(quality: nil) }
                        player.retry()
                    }
                }
            }
        }
    }

    private func convert(_ path: String, _ to: String) async {
        await actions.attempt { job = try await store.media([path]) { try $0.convert(paths: [path], target: to, highQuality: false) }.first?.id }
    }

    private func button(_ title: String, _ icon: String, _ run: @escaping () async -> Void) -> some View {
        OnceButton(action: run) { _ in face(title, icon) }
    }

    private func face(_ title: String, _ icon: String) -> some View {
        HStack(spacing: 8) {
            Icon(icon, size: 18, grows: false)
            Text(title).type(.label).fontWeight(.semibold).lineLimit(1).minimumScaleFactor(0.8)
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 16).frame(minHeight: 44)
        .background(.white.opacity(0.18), in: Capsule())
        .contentShape(Capsule())
    }
}
