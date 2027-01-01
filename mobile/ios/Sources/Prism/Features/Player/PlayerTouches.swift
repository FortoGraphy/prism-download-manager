import AVFAudio
import MediaPlayer
import SwiftUI
import UIKit

/// The fingers on the picture. UIKit's recognisers, because a tap has to work at once also when
/// a second one may follow.
struct PlayerTouches: UIViewRepresentable {
    enum Side { case left, middle, right }

    /// One finger, up or down.
    enum Drag {
        case began(Side)
        /// Points since the last one; up is more than zero.
        case moved(CGFloat)
        case ended(CGFloat)
    }

    var tap: () -> Void
    /// Again within a moment on the same side: the second, third… tap.
    var again: (Side, Int) -> Void
    var hold: (Bool) -> Void
    var drag: (Drag) -> Void
    /// Two fingers: apart = fill the window.
    var fill: (Bool) -> Void

    func makeCoordinator() -> Hand { Hand(self) }

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.backgroundColor = .clear
        let hand = context.coordinator
        let tap = UITapGestureRecognizer(target: hand, action: #selector(Hand.tapped))
        let hold = UILongPressGestureRecognizer(target: hand, action: #selector(Hand.held))
        hold.minimumPressDuration = 0.4
        let pan = UIPanGestureRecognizer(target: hand, action: #selector(Hand.dragged))
        pan.maximumNumberOfTouches = 1
        let pinch = UIPinchGestureRecognizer(target: hand, action: #selector(Hand.pinched))
        for r in [tap, hold, pan, pinch] as [UIGestureRecognizer] {
            r.delegate = hand
            view.addGestureRecognizer(r)
        }
        view.isAccessibilityElement = false
        return view
    }

    func updateUIView(_: UIView, context: Context) { context.coordinator.touches = self }

    final class Hand: NSObject, UIGestureRecognizerDelegate {
        var touches: PlayerTouches
        private var last: (when: TimeInterval, side: Side, count: Int)?

        init(_ touches: PlayerTouches) { self.touches = touches }

        private func side(_ r: UIGestureRecognizer) -> Side {
            guard let view = r.view, view.bounds.width > 0 else { return .middle }
            let x = r.location(in: view).x / view.bounds.width
            return x < 0.36 ? .left : x > 0.64 ? .right : .middle
        }

        @objc func tapped(_ r: UITapGestureRecognizer) {
            let now = ProcessInfo.processInfo.systemUptime, side = side(r)
            if let last, last.side == side, side != .middle, now - last.when < 0.32 || last.count > 1 && now - last.when < 0.7 {
                self.last = (now, side, last.count + 1)
                touches.again(side, last.count)
            } else {
                last = (now, side, 1)
                touches.tap()
            }
        }

        @objc func held(_ r: UILongPressGestureRecognizer) {
            switch r.state {
            case .began: touches.hold(true)
            case .ended, .cancelled, .failed: touches.hold(false)
            default: break
            }
        }

        @objc func dragged(_ r: UIPanGestureRecognizer) {
            guard let view = r.view else { return }
            switch r.state {
            case .began: touches.drag(.began(side(r)))
            case .changed:
                touches.drag(.moved(-r.translation(in: view).y))
                r.setTranslation(.zero, in: view)
            case .ended: touches.drag(.ended(-r.velocity(in: view).y))
            case .cancelled, .failed: touches.drag(.ended(0))
            default: break
            }
        }

        @objc func pinched(_ r: UIPinchGestureRecognizer) {
            guard r.state == .ended, abs(r.scale - 1) > 0.08 else { return }
            touches.fill(r.scale > 1)
        }

        /// Only up and down; sideways belongs to the system and to the page.
        func gestureRecognizerShouldBegin(_ r: UIGestureRecognizer) -> Bool {
            guard let pan = r as? UIPanGestureRecognizer, let view = r.view else { return true }
            let v = pan.velocity(in: view)
            return abs(v.y) > abs(v.x)
        }

        func gestureRecognizer(_ a: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith b: UIGestureRecognizer) -> Bool { false }
    }
}

/// The volume of the phone. The system lets an app change it only through its own slider.
struct SystemVolume: UIViewRepresentable {
    final class Knob {
        fileprivate weak var slider: UISlider?
        var value: Float { slider?.value ?? AVAudioSession.sharedInstance().outputVolume }
        var works: Bool { slider != nil }
        func set(_ new: Float) { slider?.value = min(1, max(0, new)) }
    }

    let knob: Knob

    func makeUIView(context _: Context) -> UIView {
        let view = MPVolumeView(frame: CGRect(x: 0, y: 0, width: 100, height: 20))
        // Seen by nobody, but it must be there: with it the system doesn't draw its own bar over the video.
        view.alpha = 0.001
        view.isUserInteractionEnabled = false
        view.accessibilityElementsHidden = true
        knob.slider = view.subviews.lazy.compactMap { $0 as? UISlider }.first
        return view
    }

    func updateUIView(_ view: UIView, context _: Context) {
        if knob.slider == nil { knob.slider = view.subviews.lazy.compactMap { $0 as? UISlider }.first }
    }
}
