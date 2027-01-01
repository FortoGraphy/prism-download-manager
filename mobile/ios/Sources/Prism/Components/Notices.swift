import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The short messages at the bottom of the screen. One at a time; a new one replaces the old.
///
/// `notices.say(t("Copied"))`, `notices.undo(t("Removed from the list")) { … }`,
/// `notices.fail(error)`.
@Observable
final class Notices {
    struct Notice: Identifiable {
        let id = UUID()
        var text: String
        var icon: String
        var tone: Tone
        var button: (title: String, action: () async -> Void)?
        var isUndo = false
        /// How long it stays.
        var seconds = 0.0
        /// The user has put it away; for Undo that means no.
        var refused: (() -> Void)?
        /// Only says something, so anything newer may take its place.
        var passes: Bool { button == nil && tone != .danger && tone != .warning }
    }

    private(set) var current: Notice?
    @ObservationIgnored private var timer: Task<Void, Never>?
    /// What a "fix" button of an error opens; set by the app.
    @ObservationIgnored var fixing: ((Fix) -> (() async -> Void)?)?

    /// Something happened.
    func say(_ text: String, icon: String = "check", tone: Tone = .success) {
        show(Notice(text: text, icon: icon, tone: tone), seconds: 2.5)
    }

    /// Something happened, and a button leads to more about it.
    func offer(_ text: String, icon: String = "info", tone: Tone = .info, button: String, _ action: @escaping () async -> Void) {
        show(Notice(text: text, icon: icon, tone: tone, button: (button, action)), seconds: 6)
    }

    /// Something was taken away and can come back. Returns its number for `close`.
    @discardableResult
    func undo(_ text: String, icon: String = "trash", seconds: Double = 6, refused: (() -> Void)? = nil, _ action: @escaping () async -> Void) -> UUID {
        let notice = Notice(text: text, icon: icon, tone: .neutral, button: (t("Undo"), action), isUndo: true, refused: refused)
        show(notice, seconds: seconds)
        return notice.id
    }

    /// Something didn't work. Stopping it is not an error and says nothing.
    func fail(_ error: any Error) {
        guard let p = Problem(error) else { return }
        var notice = Notice(text: t(p.text), icon: "warning", tone: .danger)
        if let title = p.fix.button?.title, let action = fixing?(p.fix) { notice.button = (title, action) }
        show(notice, seconds: 5)
        Haptics.shared.play(.refused)
    }

    /// `only`: not when something newer has its place.
    func close(_ only: UUID? = nil) {
        guard only == nil || only == current?.id else { return }
        timer?.cancel()
        current = nil
    }

    /// The user doesn't want to see it any more.
    func putAway() {
        let refused = current?.refused
        close()
        refused?()
    }

    /// Who listens to the screen needs longer to get to the button.
    static func time(_ seconds: Double) -> Double { UIAccessibility.isVoiceOverRunning ? max(20, seconds) : seconds }

    private func show(_ notice: Notice, seconds: Double) {
        timer?.cancel()
        let seconds = Self.time(seconds)
        var notice = notice
        notice.seconds = seconds
        current = notice
        if UIAccessibility.isVoiceOverRunning { UIAccessibility.post(notification: .announcement, argument: notice.text) }
        timer = Task {
            try? await Task.sleep(for: .seconds(seconds))
            if !Task.isCancelled { current = nil }
        }
    }
}

/// Where `Notices` appear; the shell puts it above the bottom bar.
struct NoticeBar: View {
    /// Its turn has come (`OverBar`).
    var shown = true
    @Environment(Notices.self) private var notices
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme
    @State private var drag = CGSize.zero
    @GestureState private var down = false

    var body: some View {
        ZStack {
            if shown, let n = notices.current {
                bar(n)
                    .id(n.id)
                    .transition(Moves.from(.bottom, calm))
            }
        }
        .animation(Moves.change(calm), value: shown ? notices.current?.id : nil)
    }

    private func bar(_ n: Notices.Notice) -> some View {
        HStack(spacing: 10) {
            Icon(n.icon, size: 20).foregroundStyle(theme.tone(n.tone))
            // The dot between two facts stays with the first one, not at the beginning of the second line.
            Text(n.text.replacingOccurrences(of: " · ", with: "\u{a0}· ")).type(.body).frame(maxWidth: .infinity, alignment: .leading)
            if let button = n.button {
                OnceButton {
                    // What comes back is seen at once; reading the lists again may take a while.
                    if n.isUndo { notices.close(n.id) }
                    await button.action()
                    notices.close(n.id)
                } label: { _ in
                    Text(button.title).type(.label).fontWeight(.semibold)
                        .foregroundStyle(theme.accent)
                        .padding(.horizontal, 10)
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                }
                .accessibilityIdentifier(n.isUndo ? "undo" : "notice.button")
            }
        }
        .foregroundStyle(theme.text)
        .padding(.leading, 16)
        .padding(.vertical, 6)
        .frame(minHeight: 54)
        .floatClose { notices.putAway() }
        .overlay(alignment: .bottom) { if !calm { TimeLeft(seconds: n.seconds).padding(.horizontal, 18) } }
        .floats(radius: 22)
        .frame(maxWidth: 520)
        .padding(.horizontal, 16)
        // A tap beside "Undo" must not be the one that loses it.
        .onTapGesture { if !n.isUndo { notices.close() } }
        .offset(x: drag.width, y: max(0, drag.height))
        .opacity(1 - min(0.7, Double(abs(drag.width) + max(0, drag.height)) / 260))
        .gesture(
            DragGesture(minimumDistance: 10)
                .updating($down) { _, down, _ in down = true }
                .onChanged { drag = $0.translation }
                .onEnded { v in
                    if v.translation.height > 26 || abs(v.translation.width) > 90 { notices.putAway() }
                    withAnimation(Moves.quick(calm)) { drag = .zero }
                }
        )
        .settles(down) { if drag != .zero { withAnimation(Moves.quick(calm)) { drag = .zero } } }
        .accessibilityElement(children: .contain)
        .accessibilityAction(.escape) { notices.putAway() }
    }
}

/// A line that gets shorter until the message goes away by itself.
private struct TimeLeft: View {
    let seconds: Double
    @State private var over = false
    @Environment(\.theme) private var theme

    var body: some View {
        Capsule().fill(theme.accent).frame(height: 3)
            // Never quite nothing: a picture without any width can't be turned back into its place.
            .scaleEffect(x: over ? 0.001 : 1, anchor: .leading)
            .onAppear { withAnimation(.linear(duration: seconds)) { over = true } }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

extension View {
    /// The cross at the end of what stands above the bar: everybody sees that it can be put away.
    func floatClose(_ close: @escaping () -> Void) -> some View {
        HStack(spacing: 0) {
            self
            FloatClose(close: close)
        }
    }
}

private struct FloatClose: View {
    let close: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: close) {
            Icon("close", size: 17, grows: false).foregroundStyle(theme.text2).frame(width: 46, height: 46).contentShape(Rectangle())
        }
        .buttonStyle(PressStyle())
        .accessibilityLabel(t("Close"))
        .accessibilityIdentifier("float.close")
    }
}
