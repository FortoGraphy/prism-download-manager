import Foundation
import Observation
import PrismCore

/// Whether Downloads offers "Keep going with the screen off". Nobody looks for that switch, and nobody
/// needs it before the system has really stopped a download; so it is offered then, on one card, and
/// never again once that was closed or the setting was on.
@Observable
final class KeepOffer {
    static let shared = KeepOffer()

    /// The setting it offers.
    nonisolated static let path = "mobile.background.keepAwake"

    nonisolated struct State: Equatable, Sendable {
        /// The system stopped something, or puts it off, and the user hasn't been back since. The system can
        /// end Prism before they are, so this is kept on the disk.
        var due = false
        /// The card is there.
        var stands = false
        var over = false

        /// `left`: what stopped isn't here yet. When the system has finished it meanwhile, there is nothing to
        /// be told about.
        mutating func back(left: Bool) {
            if due, left, !over { stands = true }
            due = false
        }

        mutating func close() { (stands, over) = (false, true) }

        /// "Only while Prism is open" is a wish not to go on.
        func shows(on: Bool, mode: BackgroundMode) -> Bool { stands && !over && !on && mode != .appOnly }

        init() {}

        init(_ kept: [String]) { (due, stands, over) = (kept.contains("due"), kept.contains("stands"), kept.contains("over")) }

        var kept: [String] { [(due, "due"), (stands, "stands"), (over, "over")].filter(\.0).map(\.1) }
    }

    private(set) var state: State { didSet { if state != oldValue { defaults.set(state.kept, forKey: Self.key) } } }
    @ObservationIgnored private let defaults: UserDefaults
    private static let key = "offer.keepAwake"

    init(_ defaults: UserDefaults = .standard) {
        self.defaults = defaults
        state = State(defaults.array(forKey: Self.key) as? [String] ?? [])
    }

    func due(_ now: Bool) { if state.due != now { state.due = now } }
    func back(left: Bool) { state.back(left: left) }
    func close() { state.close() }

    func shows(_ settings: AppSettings?) -> Bool {
        #if PRISM_STORE
        false
        #else
        // Before the settings are here nothing is known.
        settings.map { state.shows(on: $0.mobile.background.keepAwake, mode: $0.mobile.background.mode) } ?? false
        #endif
    }
}
