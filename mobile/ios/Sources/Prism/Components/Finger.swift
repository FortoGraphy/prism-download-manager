import SwiftUI
import UIKit

/// How long the finger has been on the screen, by the time of the touches themselves. A list that is
/// still gliding, or a row that changes its place, makes the gesture of holding give up; the button
/// under the finger then takes the end of a long hold for a tap.
final class Finger: UIGestureRecognizer {
    struct Stay: Equatable {
        /// When it came down and went up, by the touch; nil: it is still there.
        var down: TimeInterval
        var up: TimeInterval?
        /// When the app heard the last of it, by its own clock.
        var heard: TimeInterval

        /// It holds, or it was just lifted after holding. Without a finger (VoiceOver, a keyboard) the
        /// last one says nothing about a tap.
        nonisolated func held(now: TimeInterval) -> Bool {
            if let up { up - down >= hold && now - heard < 1 } else { now - heard >= hold }
        }
    }

    /// What counts as holding.
    nonisolated static let hold: TimeInterval = 0.4

    /// The last finger.
    private(set) static var last: Stay?
    static var held: Bool { last?.held(now: ProcessInfo.processInfo.systemUptime) ?? false }

    /// Waits until no finger is on the screen: what lies under one doesn't move away. Not for ever; the end
    /// of a touch can get lost.
    static func up() async {
        for _ in 0..<160 {
            guard let last, last.up == nil, !Task.isCancelled else { return }
            try? await Task.sleep(for: .milliseconds(50))
        }
    }

    /// It only watches: it recognizes nothing and takes nothing from anybody.
    private init() {
        super.init(target: nil, action: nil)
        cancelsTouchesInView = false
        delaysTouchesBegan = false
        delaysTouchesEnded = false
    }

    // A scroll that begins would take the rest of the touch away from it.
    override func canBePrevented(by _: UIGestureRecognizer) -> Bool { false }
    override func canPrevent(_: UIGestureRecognizer) -> Bool { false }

    /// It heard no end of the touch: then nobody held anything.
    override func reset() {
        super.reset()
        if let last = Self.last, last.up == nil { Self.last?.up = last.down }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        super.touchesBegan(touches, with: event)
        Stir.shared.touched()
        // A second finger beside the first one changes nothing.
        guard numberOfTouches <= touches.count, let t = touches.first else { return }
        Self.last = Stay(down: t.timestamp, up: nil, heard: ProcessInfo.processInfo.systemUptime)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
        super.touchesEnded(touches, with: event)
        over(touches)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
        super.touchesCancelled(touches, with: event)
        over(touches)
    }

    private func over(_ touches: Set<UITouch>) {
        Stir.shared.touched()
        if let t = touches.first, let last = Self.last {
            Self.last = Stay(down: last.down, up: t.timestamp, heard: ProcessInfo.processInfo.systemUptime)
        }
        state = .failed
    }

    /// Behind the whole app: watches every finger in its window, over sheets too.
    struct Watch: UIViewRepresentable {
        func makeUIView(context _: Context) -> UIView { Host() }
        func updateUIView(_: UIView, context _: Context) {}

        private final class Host: UIView {
            private let finger = Finger()

            override func didMoveToWindow() {
                super.didMoveToWindow()
                finger.view?.removeGestureRecognizer(finger)
                window?.addGestureRecognizer(finger)
            }
        }
    }
}
