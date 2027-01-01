import Foundation

/// Waits for an answer that may never come, or come twice.
public enum Once {
    /// The first answer counts. After `seconds` it is `late`, and what comes then is thrown away.
    public static func answer<T: Sendable>(
        within seconds: Double, or late: T, isolation: isolated (any Actor)? = #isolation, _ ask: (@escaping @Sendable (T) -> Void) -> Void
    ) async -> T {
        await withCheckedContinuation { c in
            let wait = Locked<CheckedContinuation<T, Never>?>(c)
            @Sendable func answer(_ value: T) { wait.withLock { w in defer { w = nil }; return w }?.resume(returning: value) }
            ask(answer)
            DispatchQueue.global().asyncAfter(deadline: .now() + seconds) { answer(late) }
        }
    }
}
