import UIKit

/// Whether the screen may go dark by itself. Two want it to stay lit: downloads, when the user chose
/// so, and files on their way to another device. One of them must not undo what the other wants.
enum ScreenLight {
    static var downloads = false { didSet { follow() } }
    static var sending = false { didSet { follow() } }

    static var stays: Bool { downloads || sending }

    private static func follow() {
        if UIApplication.shared.isIdleTimerDisabled != stays { UIApplication.shared.isIdleTimerDisabled = stays }
    }
}
