import Foundation
import Observation

/// Whether somebody has the phone in hand. Ten seconds after the last touch what only moves for
/// pleasure stands still, so a phone left lying with downloads doesn't get warm from a picture.
@Observable
final class Stir {
    static let shared = Stir()
    nonisolated static let patience: TimeInterval = 10

    private(set) var awake = true
    @ObservationIgnored private var last: TimeInterval = 0
    @ObservationIgnored private var resting: Task<Void, Never>?

    private init() { touched() }

    /// With every touch, also while a finger moves; so it does next to nothing.
    func touched() {
        last = ProcessInfo.processInfo.systemUptime
        if !awake { awake = true }
        guard resting == nil else { return }
        resting = Task { [weak self] in
            while let self {
                let left = last + Self.patience - ProcessInfo.processInfo.systemUptime
                if left <= 0 { break }
                try? await Task.sleep(for: .seconds(left + 0.1))
            }
            self?.awake = false
            self?.resting = nil
        }
    }
}
