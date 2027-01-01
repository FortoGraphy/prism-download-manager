import Foundation

/// Which of the shared links that couldn't be read the user was told about. Prism tries them again at each
/// start and they keep their card on Downloads, so what comes of that by itself is said once. To a link
/// the user has just started themselves there is always an answer, also when it is the same as before.
final class ToldShares {
    private let defaults: UserDefaults
    private static let key = "shares.told"
    /// How many times something was said in this run, and the last time for each.
    private(set) var said = 0
    private var last: [String: Int] = [:]

    init(defaults: UserDefaults = .standard) { self.defaults = defaults }

    /// Whether to say it now. `since`: the user started it when `said` was this much. The same failure comes
    /// as an event and as the answer to them, in any order, and is said by the first of the two.
    func say(_ id: String, since: Int? = nil) -> Bool {
        let told = defaults.array(forKey: Self.key) as? [String] ?? []
        if let since { guard last[id, default: 0] <= since else { return false } } else if told.contains(id) { return false }
        said += 1
        last[id] = said
        if !told.contains(id) { defaults.set(Array((told + [id]).suffix(100)), forKey: Self.key) }
        return true
    }
}
