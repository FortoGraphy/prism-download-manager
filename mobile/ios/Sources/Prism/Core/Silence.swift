#if !PRISM_STORE
import AVFoundation
import Foundation
import PrismShared
import UIKit

/// Plays silence, so that the system leaves Prism awake with the screen off: an app that plays isn't put
/// to sleep. Only for "Keep going with the screen off" in Settings, and only while something is left to
/// do: when, and for how long, decides `Stay`; `Background` starts and stops it.
///
/// It mixes with whatever other apps play, shows nothing on the lock screen, and Prism's own player goes on
/// as if it wasn't there.
///
/// Apple allows playing in the background only to apps that are heard (App Review Guidelines, 2.5.4), so a
/// build for a store must not have this. The condition PRISM_STORE leaves out all of it: this file, the
/// row in Settings and the card that offers it.
final class Silence {
    static let shared = Silence()

    /// Taken away by a call, an alarm or another app; the reason is for the log.
    var lost: (String) -> Void = { _ in }
    /// Whatever took it away is over.
    var free: () -> Void = {}

    private(set) var plays = false
    private var listening = false

    private enum Answer: Sendable { case none, yes, no(String), late }

    /// Nil when it plays, else why it doesn't. Whoever asks waits a moment for that: what happens to the
    /// downloads right then depends on it. An answer that takes longer counts as no, and nothing plays.
    func start() -> String? {
        guard !plays else { return nil }
        listen()
        let answer = Locked(Answer.none), done = DispatchSemaphore(value: 0)
        AudioSession.queue.async {
            let trouble = AudioSession.beginSilence()
            let late = answer.withLock { a in
                if case .late = a { return true }
                a = trouble.map { .no($0) } ?? .yes
                return false
            }
            if late { AudioSession.endSilence() }
            done.signal()
        }
        _ = done.wait(timeout: .now() + 0.6)
        let trouble = answer.withLock { a -> String? in
            switch a {
            case .yes: return nil
            case .no(let why): return why
            case .none, .late:
                a = .late
                return "the system takes too long"
            }
        }
        plays = trouble == nil
        return trouble
    }

    func stop() {
        guard plays else { return }
        plays = false
        AudioSession.queue.async { AudioSession.endSilence() }
    }

    /// It can stop without a word, for example with the headphones it went to.
    func look() {
        guard plays else { return }
        AudioSession.queue.async {
            guard !AudioSession.keepSilence() else { return }
            DispatchQueue.main.async { MainActor.assumeIsolated { Self.shared.gone("it stopped") } }
        }
    }

    private func gone(_ why: String) {
        guard plays else { return }
        stop()
        lost(why)
    }

    private func listen() {
        guard !listening else { return }
        listening = true
        func on(_ name: Notification.Name, _ read: @escaping @Sendable (Notification) -> Int = { _ in 0 }, _ run: @escaping @MainActor @Sendable (Int) -> Void) {
            // On whatever thread it comes, and never with a wait for the main one.
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { n in
                let what = read(n)
                OnMain.run { run(what) }
            }
        }
        on(AVAudioSession.interruptionNotification, { Int($0.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt ?? 99) }) { [weak self] kind in
            switch AVAudioSession.InterruptionType(rawValue: UInt(kind)) {
            case .began: self?.gone("a call, an alarm or another app")
            // Also when the system doesn't recommend to go on: that is about being heard.
            case .ended: self?.free()
            default: break
            }
        }
        #if !ISIM
        // From iOS 27 on these two say it, and the one above is only kept for older apps.
        if #available(iOS 27, *) {
            on(AVAudioSession.didBecomeInactiveNotification, {
                ($0.userInfo?[AVAudioSession.deactivationContextKey] as? AVAudioSession.DeactivationContext)?.source.rawValue ?? 0
            }) { [weak self] source in
                if source == AVAudioSession.DeactivationSource.system.rawValue { self?.gone("the system took the sound") }
            }
            on(AVAudioSession.resumptionRecommendationNotification) { [weak self] _ in self?.free() }
        }
        #endif
        on(AVAudioSession.routeChangeNotification) { [weak self] _ in self?.look() }
        // Everything made before is dead then, and a new one can be made at once.
        on(AVAudioSession.mediaServicesWereResetNotification) { [weak self] _ in
            self?.gone("the system lost its media service")
            self?.free()
        }
    }
}

/// On `queue` only.
nonisolated extension AudioSession {
    /// Ten seconds of nothing, again and again.
    private static let nothing: Data = {
        let rate: UInt32 = 8000, bytes = rate * 2 * 10
        var d = Data()
        func number<T: FixedWidthInteger>(_ n: T) { withUnsafeBytes(of: n.littleEndian) { d.append(contentsOf: $0) } }
        d.append(contentsOf: Array("RIFF".utf8))
        number(36 + bytes)
        d.append(contentsOf: Array("WAVEfmt ".utf8))
        number(UInt32(16))
        // PCM, one channel.
        number(UInt16(1))
        number(UInt16(1))
        number(rate)
        number(rate * 2)
        number(UInt16(2))
        number(UInt16(16))
        d.append(contentsOf: Array("data".utf8))
        number(bytes)
        d.append(Data(count: Int(bytes)))
        return d
    }()

    /// Nil when it plays.
    static func beginSilence() -> String? {
        endSilence()
        let s = AVAudioSession.sharedInstance()
        // What Prism's own player has only paused keeps its place on the lock screen. Not when another app
        // plays: that one would fall silent.
        var trouble = "no sound"
        for own in taken && !s.isOtherAudioPlaying ? [true, false] : [false] {
            do {
                if !own { try s.setCategory(.playback, options: .mixWithOthers) }
                try s.setActive(true)
                let p = try AVAudioPlayer(data: nothing)
                p.numberOfLoops = -1
                guard p.play() else { continue }
                silence = p
                return nil
            } catch {
                let e = error as NSError
                trouble = "\(e.domain) \(e.code)"
            }
        }
        if !taken { try? s.setActive(false, options: .notifyOthersOnDeactivation) }
        return trouble
    }

    /// False when it can't go on.
    static func keepSilence() -> Bool {
        guard let silence else { return false }
        return silence.isPlaying || silence.play()
    }

    static func endSilence() {
        guard let p = silence else { return }
        p.stop()
        silence = nil
        if !taken { try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation) }
    }
}
#endif
