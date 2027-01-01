import ActivityKit
import PrismShared
import SwiftUI
import WidgetKit

@main
struct PrismWidgets: WidgetBundle {
    var body: some Widget {
        DownloadLiveActivity()
    }
}

/// Downloads on the lock screen and in the Dynamic Island.
struct DownloadLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: DownloadActivity.self) { context in
            LockScreen(state: context.state, stale: context.isStale)
                .environment(\.theme, theme(context.attributes))
                .activityBackgroundTint(Color(.sRGB, red: 0.05, green: 0.055, blue: 0.08, opacity: 0.86))
                .activitySystemActionForegroundColor(.white)
                .widgetURL(PrismLink.downloads.url)
        } dynamicIsland: { context in
            let theme = theme(context.attributes)
            let state = context.state
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    PrismMark(size: 38).padding(.leading, 4)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Text(state.speed)
                        .font(.system(size: 17, weight: .semibold)).monospacedDigit()
                        .padding(.trailing, 4)
                }
                DynamicIslandExpandedRegion(.center) {
                    Text(state.title).font(.system(size: 15, weight: .semibold)).lineLimit(1)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(spacing: 8) {
                        Beams(state: state)
                        Facts(state: state)
                    }
                    .padding(.horizontal, 4)
                    .environment(\.theme, theme)
                }
            } compactLeading: {
                PrismMark(size: 22)
            } compactTrailing: {
                Ring(state: state).environment(\.theme, theme)
            } minimal: {
                Ring(state: state).environment(\.theme, theme)
            }
            .widgetURL(PrismLink.downloads.url)
            .keylineTint(theme.accent)
        }
    }

    /// The lock screen and the island are always dark.
    private func theme(_ a: DownloadActivity) -> Theme { Theme(dark: true, accent: a.accent, customAccent: a.customAccent) }
}

private struct LockScreen: View {
    let state: DownloadActivity.ContentState
    let stale: Bool

    var body: some View {
        HStack(spacing: 14) {
            PrismMark(size: 48)
            VStack(alignment: .leading, spacing: 7) {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text(state.title).font(.system(size: 16, weight: .semibold)).lineLimit(1)
                    Spacer(minLength: 0)
                    if !stale { Text(state.speed).font(.system(size: 15, weight: .semibold)).monospacedDigit() }
                }
                Beams(state: state)
                Facts(state: state)
            }
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(state.spoken)
    }
}

private struct Facts: View {
    let state: DownloadActivity.ContentState

    var body: some View {
        HStack(spacing: 10) {
            Text(state.detail).lineLimit(1)
            Spacer(minLength: 0)
            Text(state.left).lineLimit(1)
        }
        .font(.system(size: 13)).monospacedDigit()
        .foregroundStyle(.white.opacity(0.72))
    }
}

/// One bar for each running download, in the colour of its beam in the app.
private struct Beams: View {
    let state: DownloadActivity.ContentState
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 4) {
            ForEach(state.beams.indices, id: \.self) { i in
                let beam = state.beams[i]
                GeometryReader { g in
                    ZStack(alignment: .leading) {
                        Capsule().fill(.white.opacity(0.18))
                        Capsule().fill(color(beam)).frame(width: max(5, g.size.width * min(1, max(0, beam.fraction ?? 0))))
                    }
                }
                .frame(height: state.beams.count > 2 ? 4 : 5)
            }
        }
    }

    private func color(_ beam: DownloadActivity.ContentState.Beam) -> Color {
        switch state.phase {
        case .running: theme.ray(beam.ray)
        case .done: theme.success
        case .failed: theme.danger
        case .waiting, .paused: .white.opacity(0.5)
        }
    }
}

private struct Ring: View {
    let state: DownloadActivity.ContentState
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack {
            Circle().stroke(.white.opacity(0.22), lineWidth: 3)
            if let f = state.fraction {
                Circle().trim(from: 0, to: min(1, max(0.02, f)))
                    .stroke(state.phase == .failed ? theme.danger : theme.accent, style: StrokeStyle(lineWidth: 3, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
            if state.phase == .done { Icon("check", size: 12, grows: false).foregroundStyle(theme.success) }
        }
        .frame(width: 20, height: 20)
        .padding(1)
        .accessibilityLabel(state.spoken)
    }
}
