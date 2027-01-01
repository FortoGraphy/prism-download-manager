import UIKit

/// The few vibrations of the app. Off in Settings › Vibrations, and then
/// nothing here does anything.
final class Haptics {
    static let shared = Haptics()

    enum Kind {
        /// A download was added.
        case added
        case completed
        /// A long press took hold of something.
        case hold
        /// It can't be done.
        case refused
    }

    var enabled = true
    private let notice = UINotificationFeedbackGenerator()
    private let impact = UIImpactFeedbackGenerator(style: .medium)

    func play(_ kind: Kind) {
        guard enabled, UIApplication.shared.applicationState == .active else { return }
        switch kind {
        case .added: impact.impactOccurred(intensity: 0.7)
        case .completed: notice.notificationOccurred(.success)
        case .hold: impact.impactOccurred()
        case .refused: notice.notificationOccurred(.error)
        }
    }
}
