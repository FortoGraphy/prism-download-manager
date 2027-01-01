import SwiftUI

extension View {
    /// Puts back what a finger has moved, when the system took the touch away (a call, the notification
    /// centre, a swipe home): such a gesture never ends. `down`: its `@GestureState`, which goes back also then.
    /// A moment later, so that a gesture that did end can do its part first.
    func settles(_ down: Bool, _ back: @escaping () -> Void) -> some View {
        task(id: down) {
            guard !down, (try? await Task.sleep(for: .milliseconds(600))) != nil else { return }
            back()
        }
    }
}
