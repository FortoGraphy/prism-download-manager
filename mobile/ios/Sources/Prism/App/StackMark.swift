#if !ISIM
import Darwin
import Foundation
import os

/// How much of the main thread's stack the screens use. An iPhone gives it 1 MB and ends the app
/// past that; the simulator gives 8, so it wouldn't show there. What lies under the stack is painted
/// at the start, and the deepest place where the paint is gone goes to the log (tools/walk.py reads it)
/// and, on a phone, among the last steps of LastRun.
enum StackMark {
    private static let paint: UInt64 = 0x5052_4953_4D21_5052
    private static var low = 0
    private static var top = 0
    private static var most = 0
    #if targetEnvironment(simulator)
    private static let every = 0.5, step = 8
    #else
    private static let every = 2.0, step = 64
    #endif
    private static let log = Logger(subsystem: "app.prism.mobile", category: "stack")

    static func begin() {
        let me = pthread_self()
        top = Int(bitPattern: pthread_get_stackaddr_np(me))
        let size = pthread_get_stacksize_np(me)
        var here = 0
        let now = withUnsafeMutablePointer(to: &here) { Int(bitPattern: $0) }
        low = max(top - size + 65536, top - (4 << 20)) & ~15
        guard top > now, now - 32768 > low else { return }
        for place in stride(from: low, to: now - 32768, by: 8) { UnsafeMutablePointer<UInt64>(bitPattern: place)?.pointee = paint }
        log.notice("stack has \(size / 1024, privacy: .public) KB")
        let t = Timer.scheduledTimer(withTimeInterval: every, repeats: true) { _ in MainActor.assumeIsolated { look() } }
        t.tolerance = every / 4
    }

    private static func look() {
        var place = low
        while place < top, UnsafePointer<UInt64>(bitPattern: place)?.pointee == paint { place += 8 }
        let used = (top - place) / 1024
        guard used >= most + step else { return }
        most = used
        log.notice("stack used \(used, privacy: .public) KB")
        #if !targetEnvironment(simulator)
        LastRun.step("stack \(used) KB")
        #endif
    }
}
#endif
