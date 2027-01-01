import Foundation
import PrismCore
import PrismShared
import SwiftUI

/// The settings as the screens show them: the core's, and on top of them what was just changed
/// and is still being written. A tap is seen at once, and when the core refuses it goes back.
@Observable
final class SettingsDesk {
    static let shared = SettingsDesk()

    private(set) var sections: [SettingsSection] = []
    /// Written by the core in a moment, as JSON.
    private var waiting: [String: String] = [:]
    /// Groups whose "More settings" are open.
    var opened: Set<String> = []

    @ObservationIgnored private var writing: Set<String> = []
    @ObservationIgnored private var cache: (json: String, waiting: [String: String], values: Values)?

    func values(_ settings: AppSettings?) -> Values {
        let json = settings?.json ?? ""
        let waiting = waiting
        if let c = cache, c.waiting == waiting, c.json == json { return c.values }
        let values = waiting.reduce(Values(json)) { $0.with($1.key, $1.value) }
        cache = (json, waiting, values)
        return values
    }

    /// The parts of Settings. They don't change while Prism runs.
    func read(_ store: PrismStore) async throws -> [SettingsSection] {
        if sections.isEmpty {
            sections = try await store.run { $0.settingsSchema() }
            #if PRISM_STORE
            // Without `Silence` it would do nothing.
            sections = sections.map { s in
                var s = s
                for i in s.groups.indices { s.groups[i].rows.removeAll { $0.path == KeepOffer.path } }
                return s
            }
            #endif
        }
        return sections
    }

    /// Several changes of one setting follow each other, and only the newest is written.
    func set(_ path: String, _ value: SettingValue, _ actions: Actions) {
        waiting[path] = value.json
        guard writing.insert(path).inserted else { return }
        Task {
            while let json = waiting[path] {
                await actions.attempt { try await actions.store.set(path, .json(json)) }
                if waiting[path] == json { waiting[path] = nil }
            }
            writing.remove(path)
        }
    }

    /// The same for a panel that stays open until it is written. Its error stands in the panel.
    func write(_ path: String, _ value: SettingValue, _ store: PrismStore) async throws { try await store.set(path, value) }
}
