import Darwin
import Foundation
import PrismCore
import PrismShared
import UIKit
#if !ISIM
import MachO
import MetricKit
#endif

/// How Prism ended the last time, for Settings › Diagnostics.
///
/// While it runs, its last steps stand in a small file ("the player: a file, opening"), without
/// names or addresses. When it crashes, what ended it and where goes into another one. The next
/// start reads both. Nothing leaves the phone by itself.
nonisolated enum LastRun {
    private static let folder = Folders.data.appendingPathComponent("Run", isDirectory: true)
    private static let stepsFile = folder.appendingPathComponent("steps.txt")
    private static let faultFile = folder.appendingPathComponent("fault.txt")
    private static let wordsFile = folder.appendingPathComponent("words.txt")

    private struct Now {
        var file: Int32 = -1
        /// Where the app is in the memory of this run, to find the places of a crash.
        var parts = "-"
        var steps: [String] = []
        var front = false
        var size = 0
    }

    private static let now = Locked(Now())
    private static let clock: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "HH:mm:ss.SSS"
        return f
    }()

    /// Of the run before this one: nil when it ended as it should.
    private static let before = Locked<String?>(nil)

    /// First of all at every start.
    static func begin() {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let old = read()
        before.withLock { $0 = old }
        for f in [stepsFile, faultFile, wordsFile] { try? FileManager.default.removeItem(at: f) }
        now.withLock { $0.file = Darwin.open(stepsFile.path, O_RDWR | O_CREAT, 0o600) }
        watch()
        step("start")
    }

    // ----- while it runs

    /// The next thing Prism does. Said before it, so that the last one is the one that ended it.
    /// No names, titles or addresses.
    static func step(_ what: String) {
        now.withLock { s in
            let line = "\(clock.string(from: Date())) \(what)"
            s.steps.append(line)
            if s.steps.count > 24 { s.steps.removeFirst(s.steps.count - 24) }
            write(&s)
            // The system's own chatter lands there too, for as long as Prism runs.
            if spoken >= 0, lseek(spoken, 0, SEEK_END) > 1 << 20 { ftruncate(spoken, 0) }
        }
    }

    /// Prism is on the screen. Whoever ends it there didn't mean to.
    static func front(_ on: Bool) {
        now.withLock { s in
            s.front = on
            write(&s)
        }
    }

    private static func write(_ s: inout Now) {
        guard s.file >= 0 else { return }
        var text = "\(build)\n\(s.front ? "front" : "behind")\n\(s.parts)\n" + s.steps.joined(separator: "\n") + "\n"
        // One write into the same place: it is there also when the app ends in the next moment.
        let count = text.utf8.count
        text.withUTF8 { _ = pwrite(s.file, $0.baseAddress, $0.count, 0) }
        if count < s.size { ftruncate(s.file, off_t(count)) }
        s.size = count
    }

    private static var build: String { AppFiles.version + " " + (Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "") }

    // ----- the end

    /// What ended the app writes here. Opened before, because then only `write` may be used.
    nonisolated(unsafe) private static var fault: Int32 = -1
    /// What Swift says on its own; see `watch`.
    nonisolated(unsafe) private static var spoken: Int32 = -1
    /// Where the stack of the main thread begins.
    nonisolated(unsafe) private static var top = 0
    nonisolated(unsafe) private static let frames = UnsafeMutablePointer<UnsafeMutableRawPointer?>.allocate(capacity: 128)

    private static func watch() {
        #if !ISIM
        top = Int(bitPattern: pthread_get_stackaddr_np(pthread_self()))
        fault = Darwin.open(faultFile.path, O_WRONLY | O_CREAT | O_APPEND, 0o600)
        guard fault >= 0 else { return }
        let base = _dyld_get_image_header(0).map { String(UInt(bitPattern: $0), radix: 16) } ?? "?"
        now.withLock { $0.parts = "Prism begins at 0x\(base)" }
        NSSetUncaughtExceptionHandler { e in
            LastRun.say("exception \(e.name.rawValue): \(e.reason ?? "")\n" + e.callStackSymbols.joined(separator: "\n") + "\n")
        }
        // On a stack of its own: when the main one is full, nothing could be written from there.
        var spare = stack_t()
        spare.ss_size = 128 << 10
        spare.ss_sp = UnsafeMutableRawPointer.allocate(byteCount: spare.ss_size, alignment: 16)
        sigaltstack(&spare, nil)
        for s in [SIGABRT, SIGILL, SIGTRAP, SIGFPE, SIGBUS, SIGSEGV, SIGSYS] {
            var act = sigaction()
            act.sa_flags = SA_ONSTACK | SA_SIGINFO
            act.__sigaction_u.__sa_sigaction = { s, _, context in
                // The system makes its own report from what follows.
                signal(s, SIG_DFL)
                LastRun.caught(s, context)
            }
            sigaction(s, &act, nil)
        }
        #if !targetEnvironment(simulator)
        // Swift says the reason of a fatal error only here.
        let words = Darwin.open(wordsFile.path, O_WRONLY | O_CREAT | O_APPEND, 0o600)
        if words >= 0 {
            dup2(words, STDERR_FILENO)
            spoken = words
        }
        #endif
        #endif
    }

    #if !ISIM
    /// In the app's last moment, on the thread that broke: no memory may be asked for here.
    private static func caught(_ signal: Int32, _ context: UnsafeMutableRawPointer?) {
        guard fault >= 0 else { return }
        put("signal ")
        digit(signal / 10)
        digit(signal % 10)
        put(pthread_main_np() == 1 ? ", the main thread\n" : ", another thread\n")
        var count: Int32 = 0
        #if arch(arm64)
        // The place itself, then who called it: the frames of the thread that broke, not of this one.
        if let state = context?.assumingMemoryBound(to: ucontext_t.self).pointee.uc_mcontext?.pointee.__ss {
            let used = pthread_main_np() == 1 ? Int64(top) - Int64(state.__sp) : -1
            if used >= 0 {
                put("stack used, KB: ")
                number(used / 1024)
                put("\n")
            }
            frames[0] = UnsafeMutableRawPointer(bitPattern: UInt(state.__pc))
            count = 1
            if let fp = UnsafeMutableRawPointer(bitPattern: UInt(state.__fp)) { count += backtrace_from_fp(fp, frames + 1, 127) }
        }
        #endif
        if count == 0 { count = backtrace(frames, 128) }
        backtrace_symbols_fd(frames, count, fault)
    }

    private static func number(_ n: Int64) {
        var part: Int64 = 1
        while n / part >= 10 { part *= 10 }
        while part > 0 {
            digit(Int32(n / part % 10))
            part /= 10
        }
    }

    private static func put(_ text: StaticString) { _ = Darwin.write(fault, text.utf8Start, text.utf8CodeUnitCount) }

    private static func digit(_ n: Int32) {
        var c = UInt8(truncatingIfNeeded: 48 + n)
        _ = Darwin.write(fault, &c, 1)
    }
    #endif

    private static func say(_ text: String) {
        guard fault >= 0 else { return }
        var text = text
        text.withUTF8 { _ = Darwin.write(fault, $0.baseAddress, $0.count) }
    }

    // ----- the next start

    private static func read() -> String? {
        func text(_ f: URL) -> String { (try? Data(contentsOf: f)).map { String(decoding: $0.suffix(24 << 10), as: UTF8.self) } ?? "" }
        #if targetEnvironment(simulator) || ISIM
        // There every test ends the app from outside.
        let ends = false
        #else
        let ends = true
        #endif
        return story(steps: text(stepsFile), fault: text(faultFile), words: text(wordsFile), build: build, outside: ends)
    }

    /// What Diagnostics shows, from the three files; nil when Prism ended as it should. `outside`: an
    /// end without a trace of our own counts too, when Prism was on the screen.
    static func story(steps: String, fault: String, words: String, build: String, outside: Bool) -> String? {
        let lines = steps.split(separator: "\n").map(String.init)
        guard lines.count >= 3 else { return nil }
        let front = lines[1] == "front"
        // Only what Swift itself says about the end: other lines may hold names and addresses.
        let last = words.split(separator: "\n").filter { $0.contains("Fatal error") || $0.contains("actor executor") }.suffix(4).joined(separator: "\n")
        // An update ends the app as well; then the build is another one.
        let silent = fault.isEmpty && last.isEmpty
        if silent { guard outside, front, lines[0] == build else { return nil } }
        var out = ["Prism " + lines[0] + (front ? ", on the screen" : ", in the background"), lines[2]]
        if silent { out.append("The system ended it without a word: too much memory, a full stack, or it didn't answer.") }
        if !fault.isEmpty { out.append(clean(fault.trimmingCharacters(in: .whitespacesAndNewlines))) }
        if !last.isEmpty { out += ["", clean(last)] }
        out += ["", "Last steps:"] + lines.dropFirst(3)
        return out.joined(separator: "\n")
    }

    /// Without addresses, folders and quoted words: the reason of an exception can have any of them.
    static func clean(_ text: String) -> String {
        [#"[A-Za-z][A-Za-z0-9+.-]*://[^\s"'`)]+"#, #"magnet:[^\s"'`)]+"#, #"/(?:private|var|Users|Library|tmp)/[^\n"'`)]+"#, #"(?<=")[^"\n]{4,}(?=")"#, #"(?<=`)[^`\n]{4,}(?=`)"#]
            .reduce(text) { $0.replacingOccurrences(of: $1, with: "…", options: .regularExpression) }
    }

    /// Until `tell`: whether the run before ended badly.
    static var endedBadly: Bool { before.withLock { $0 != nil } }

    /// When the core runs: the crash into Diagnostics. True when there was one.
    static func tell() -> Bool {
        guard let what = before.withLock({ b in defer { b = nil }; return b }) else { return false }
        appProblem(kind: "crash", text: tk("Prism ended unexpectedly"), detail: what)
        return true
    }

    // ----- what the system knows about it

    #if !ISIM
    /// iOS's own reports of crashes and hangs. They come at the next start, also of what no app can
    /// catch itself: a full stack, too much memory, a main thread that didn't answer.
    private final class Reports: NSObject, MXMetricManagerSubscriber, Sendable {
        func didReceive(_ payloads: [MXDiagnosticPayload]) {
            for p in payloads {
                for c in p.crashDiagnostics ?? [] {
                    let facts = [
                        c.exceptionType.map { "exception \($0)" }, c.exceptionCode.map { "code \($0)" }, c.signal.map { "signal \($0)" }, c.terminationReason, c.virtualMemoryRegionInfo,
                        c.applicationVersion + " " + c.metaData.applicationBuildVersion,
                    ].compactMap(\.self).joined(separator: "\n")
                    let stack = String(decoding: c.callStackTree.jsonRepresentation(), as: UTF8.self).split(whereSeparator: \.isWhitespace).joined()
                    appProblem(kind: "crash", text: tk("Prism ended unexpectedly"), detail: "From iOS:\n\(facts)\n\(stack.prefix(6000))")
                }
                for h in p.hangDiagnostics ?? [] {
                    appLog(level: "warn", message: "iOS says the screen didn't answer for \(h.hangDuration)")
                }
            }
        }
    }

    private static let reports = Reports()
    /// After the core has started, which keeps the log.
    static func listen() { MXMetricManager.shared.add(reports) }
    #else
    static func listen() {}
    #endif
}
