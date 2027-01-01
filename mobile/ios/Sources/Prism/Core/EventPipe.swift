import Foundation
import PrismCore
import PrismShared

/// Carries the core's events from its threads to the screen. Progress goes over at most twice a
/// second, once while Prism isn't in sight, and only the newest of each download or transfer;
/// everything else at once and in order. Every such step draws the screen again, and that is what
/// warms a phone.
nonisolated final class EventPipe: Listener, @unchecked Sendable {
    /// Between two updates of the progress.
    static let pace = 0.5
    static let slowPace = 1.0

    private struct State {
        var events: [Event] = []
        var progress: [String: Progress] = [:]
        var waiting = false
        var urgent = false
        var last: TimeInterval = 0
        var pace = EventPipe.pace
        var target: (@MainActor @Sendable ([Event], [Progress]) -> Void)?
        var activity: Activity?

        /// Only the newest matters. Whether it can't wait: something else than its numbers is new.
        @discardableResult
        mutating func take(_ now: Activity) -> Bool {
            if case .activity = events.last { events.removeLast() }
            events.append(.activity(activity: now))
            defer { activity = now }
            guard let was = activity else { return true }
            return (was.downloading, was.queued, was.waiting, was.seeding) != (now.downloading, now.queued, now.waiting, now.seeding)
                || was.single != now.single || was.needsBackground != now.needsBackground
        }
    }

    private let state = Locked(State())

    /// Everything that came before this is handed over first.
    func connect(_ target: @escaping @MainActor @Sendable ([Event], [Progress]) -> Void) {
        state.withLock { $0.target = target }
        plan(urgent: true)
    }

    /// Prism is in sight, or not.
    func seen(_ now: Bool) { state.withLock { $0.pace = now ? Self.pace : Self.slowPace } }

    /// From now on everything waits for another `connect`.
    func hold() { state.withLock { $0.target = nil } }

    func onEvent(event: Event) {
        let urgent = state.withLock { s in
            switch event {
            case .progress(let items, let activity):
                for p in items { s.progress[p.id] = p }
                // The numbers of the whole come only here.
                if let activity { s.take(activity) }
                return false
            case .activity(let activity):
                return s.take(activity)
            case .send(.transfer(let now)) where !now.over:
                // One comes for every piece. Handled one after another they went on long after the files
                // were here, and the next question waited behind them.
                if let at = s.events.lastIndex(where: { if case .send(.transfer(let old)) = $0 { old.id == now.id } else { false } }) {
                    s.events[at] = event
                } else {
                    s.events.append(event)
                }
                return false
            default:
                s.events.append(event)
                return true
            }
        }
        plan(urgent: urgent)
    }

    private func plan(urgent: Bool) {
        let delay = state.withLock { s -> TimeInterval? in
            guard s.target != nil else { return nil }
            if s.waiting, !urgent || s.urgent { return nil }
            s.waiting = true
            s.urgent = s.urgent || urgent
            return urgent ? 0 : max(0, s.last + s.pace - ProcessInfo.processInfo.systemUptime)
        }
        guard let delay else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [self] in
            MainActor.assumeIsolated { deliver() }
        }
    }

    @MainActor
    private func deliver() {
        let (events, progress, target) = state.withLock { s in
            (s.waiting, s.urgent) = (false, false)
            guard s.target != nil else { return ([Event](), [Progress](), s.target) }
            defer {
                s.events = []
                s.progress = [:]
                s.last = ProcessInfo.processInfo.systemUptime
            }
            return (s.events, Array(s.progress.values), s.target)
        }
        guard !events.isEmpty || !progress.isEmpty else { return }
        target?(events, progress)
    }
}
