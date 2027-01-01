import PrismCore
import PrismShared
import SwiftUI

/// Nothing is here yet: a small prism, one sentence and at most one button.
struct EmptyState: View {
    let title: String
    var text: String?
    var button: (title: String, icon: String?, action: () async -> Void)?

    init(_ title: String, text: String? = nil, button: (title: String, icon: String?, action: () async -> Void)? = nil) {
        self.title = title
        self.text = text
        self.button = button
    }

    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 14) {
            PrismMark(size: 64, white: theme.dark)
            VStack(spacing: 6) {
                Text(title).type(.headline)
                if let text { Text(text).type(.body).foregroundStyle(theme.text2) }
            }
            .multilineTextAlignment(.center)
            .accessibilityElement(children: .combine)
            if let button { ActionButton(button.title, icon: button.icon, kind: .secondary, small: true, action: button.action).padding(.top, 4) }
        }
        .padding(.horizontal, 32)
        .padding(.vertical, 40)
        .frame(maxWidth: 420)
        .frame(maxWidth: .infinity)
    }
}

/// Something didn't work: the sentence, the button that helps, and the technical reason for
/// those who want it. `fix` does what the button says: to try again, or one of the repairs in `can`.
/// Any other repair would be a button that promises something else than it does.
struct ProblemState: View {
    let problem: Problem
    var can: Set<Fix> = []
    let fix: (Fix) async -> Void

    init(problem: Problem, can: Set<Fix> = [], fix: @escaping (Fix) async -> Void) {
        self.problem = problem
        self.can = can
        self.fix = fix
    }

    @Environment(\.theme) private var theme
    @State private var open = false

    var body: some View {
        VStack(spacing: 14) {
            Icon("warning", size: 30, grows: false).foregroundStyle(theme.warning)
                .frame(width: 68, height: 68)
                .background(theme.warning.opacity(theme.dark ? 0.16 : 0.12), in: Circle())
            Text(t(problem.text)).type(.body).multilineTextAlignment(.center)
            let way = Self.way(problem.fix, can)
            let button = way.button ?? (t("Try again"), "retry")
            ActionButton(button.title, icon: button.icon, kind: .secondary, small: true) { await fix(way) }
            if let detail = problem.detail, !detail.isEmpty {
                if open {
                    Text(detail).type(.mono).foregroundStyle(theme.text2).selectable()
                } else {
                    ActionButton(t("Details"), kind: .ghost, small: true) { open = true }
                }
            }
        }
        .padding(.horizontal, 32)
        .padding(.vertical, 40)
        .frame(maxWidth: 460)
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .contain)
    }
}

extension ProblemState {
    nonisolated static func way(_ fix: Fix, _ can: Set<Fix>) -> Fix { can.contains(fix) ? fix : .retry }
}

/// Rows in their future shape while something is being read.
struct SkeletonRows: View {
    var count = 6
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 2) {
            ForEach(0..<count, id: \.self) { i in
                HStack(spacing: 12) {
                    RoundedRectangle(cornerRadius: 11, style: .continuous).fill(theme.well).frame(width: Look.tile, height: Look.tile)
                    VStack(alignment: .leading, spacing: 9) {
                        Capsule().fill(theme.controlPressed).frame(width: [210, 160, 240, 180][i % 4], height: 11)
                        Capsule().fill(theme.well).frame(width: [130, 170, 110, 150][i % 4], height: 9)
                    }
                    Spacer(minLength: 0)
                }
                .frame(minHeight: 60)
            }
        }
        .breathing(0.55)
        .accessibilityElement()
        .accessibilityLabel(t("Loading…"))
    }
}

/// Goes softly darker and lighter while something is on its way. A clock and not an animation that
/// repeats for ever: it ends for certain with the view, so nothing is drawn on and on after it.
private struct Breathing: ViewModifier {
    let low: Double
    @Environment(\.calm) private var calm

    func body(content: Content) -> some View {
        if calm {
            content
        } else {
            TimelineView(.animation(minimumInterval: 1 / 30)) { time in
                let part = time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1.8) / 1.8
                content.opacity(low + (1 - low) * (0.5 - 0.5 * cos(2 * .pi * part)))
            }
        }
    }
}

extension View {
    func breathing(_ low: Double) -> some View { modifier(Breathing(low: low)) }
}

/// What a screen reads: nothing yet, the thing itself, or why not.
enum Loaded<Value> {
    case reading
    case ready(Value)
    case failed(Problem)

    var value: Value? { if case .ready(let v) = self { v } else { nil } }
}

/// Reads something when it appears and shows it: nothing for the first 300 ms, then its future
/// shape, then the thing or the error with its button. Leaving the screen stops the reading.
///
///     Loading(id: folder) { try await core.library() } content: { files in … }
struct Loading<ID: Equatable, Value, Content: View, Skeleton: View>: View {
    let id: ID
    let read: () async throws -> Value
    /// Another fix than trying again (the storage screen, Prism Browser…); what of them it can do.
    var can: Set<Fix> = []
    var fix: ((Fix) -> Void)?
    /// It always takes a while: its future shape is there from the first moment.
    var slow = false
    @ViewBuilder let content: (Value) -> Content
    @ViewBuilder let skeleton: () -> Skeleton

    init(
        id: ID, slow: Bool = false, read: @escaping () async throws -> Value, can: Set<Fix> = [], fix: ((Fix) -> Void)? = nil,
        @ViewBuilder content: @escaping (Value) -> Content, @ViewBuilder skeleton: @escaping () -> Skeleton = { SkeletonRows() }
    ) {
        self.id = id
        self.slow = slow
        self.read = read
        self.can = can
        self.fix = fix
        self.content = content
        self.skeleton = skeleton
    }

    private struct Turn: Equatable {
        var id: ID
        var again: Int
    }

    @State private var state = Loaded<Value>.reading
    @State private var late = false
    @State private var again = 0

    var body: some View {
        SwiftUI.Group {
            switch state {
            case .reading: if late || slow { skeleton() } else { Color.clear.frame(height: 200) }
            case .ready(let value): content(value)
            case .failed(let problem):
                ProblemState(problem: problem, can: fix == nil ? [] : can) { f in
                    if f == .retry || fix == nil { again += 1 } else { fix?(f) }
                }
            }
        }
        .task(id: Turn(id: id, again: again)) {
            state = .reading
            late = false
            let wait = Task {
                try await Task.sleep(for: .milliseconds(300))
                try Task.checkCancellation()
                late = true
            }
            defer { wait.cancel() }
            do {
                let value = try await read()
                if !Task.isCancelled { state = .ready(value) }
            } catch {
                if !Task.isCancelled, let p = Problem(error) { state = .failed(p) }
            }
        }
    }
}
