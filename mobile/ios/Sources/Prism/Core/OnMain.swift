import Foundation

/// Calls of the system that belong to the screen but may come on any thread.
nonisolated enum OnMain {
    /// At once when this is the main thread, else as soon as it is free. Never waits: the thread
    /// it came on may hold what the main one is waiting for. `MainActor.assumeIsolated` alone ends
    /// the app when the system calls from somewhere else.
    static func run(_ work: @escaping @MainActor @Sendable () -> Void) {
        if Thread.isMainThread { MainActor.assumeIsolated(work) } else { DispatchQueue.main.async { work() } }
    }
}
