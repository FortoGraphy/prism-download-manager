import ActivityKit
import Foundation
import PrismCore
import PrismShared
import UIKit

/// The downloads on the lock screen and in the Dynamic Island. Only a running app can change it, and
/// nobody tells an app that sleeps when it is thrown away: what is there then would stay for hours. So
/// it is there only while Prism runs, and ends when Prism goes to sleep. A notification says why.
final class LiveActivities {
    private typealias Shown = ActivityKit.Activity<DownloadActivity>

    private let store: PrismStore
    private var current: Shown?
    private var last: DownloadActivity.ContentState?
    private var lastTime: TimeInterval = 0
    private var ending: Task<Void, Never>?
    /// The system shows the progress of a continued task itself; two would be one too many.
    var quiet = false { didSet { if quiet { end(nil) } } }

    init(store: PrismStore) {
        self.store = store
        // Left from a run that was ended, or whose downloads the system goes on with. It stays, as
        // when iOS starts Prism behind the scenes for them, no new one can be made.
        let found = Shown.activities
        current = found.first
        // What it says now: its name and beams are of downloads that may not run in this start.
        last = current?.content.state
        let rest = found.dropFirst().map(\.id)
        Task { for id in rest { await Self.found(id)?.end(nil, dismissalPolicy: .immediate) } }
    }

    private var allowed: Bool {
        !quiet && store.settings?.mobile.background.liveActivity ?? true && ActivityAuthorizationInfo().areActivitiesEnabled
    }

    /// With every change of what runs.
    func follow(_ a: PrismCore.Activity) {
        guard a.downloading > 0 || current != nil else { return }
        guard allowed else {
            end(nil)
            return
        }
        // Nothing runs, and still it isn't over. A new one couldn't be made behind other apps.
        if a.downloading == 0, system > 0 || a.queued + a.waiting > 0 {
            ending?.cancel()
            ending = nil
            let state = waiting(a)
            if state != last { show(state, stale: nil) }
            return
        }
        if a.downloading == 0 {
            // Something else may start in the next moment.
            guard ending == nil else { return }
            ending = Task {
                try? await Task.sleep(for: .seconds(2))
                guard !Task.isCancelled, store.activity.downloading == 0 else { return ending = nil }
                ending = nil
                end(finalState())
            }
            return
        }
        ending?.cancel()
        ending = nil
        let now = ProcessInfo.processInfo.systemUptime
        // Behind Prism nobody sees it, and every update wakes another process. Leaving draws it anew.
        let pace: TimeInterval = UIApplication.shared.applicationState == .active ? 15 : 2
        guard current == nil || now - lastTime >= pace else { return }
        let state = running(a)
        guard state != last else { return }
        // A number that hasn't changed for this long is no longer true.
        show(state, stale: Date(timeIntervalSinceNow: 90))
        lastTime = now
    }

    /// The user leaves: from now on it is what they see.
    func leaving() {
        lastTime = 0
        follow(store.activity)
    }

    /// Prism goes to sleep. What the system goes on with is said for a while longer, but only on the lock
    /// screen: what has ended leaves the Dynamic Island at once.
    func sleep() async {
        guard current != nil else { return }
        let a = store.activity
        ending?.cancel()
        ending = nil
        let task = if a.downloading + a.queued + a.waiting + UInt32(system) == 0 { end(finalState()) } else { end(system > 0 ? waiting(a) : nil, stays: 15 * 60) }
        await task?.value
    }

    /// Prism is being ended. The system waits a moment for it, on the main thread.
    nonisolated static func endAll() {
        let done = DispatchSemaphore(value: 0)
        Task.detached {
            for one in Shown.activities { await one.end(nil, dismissalPolicy: .immediate) }
            done.signal()
        }
        _ = done.wait(timeout: .now() + 2)
    }

    /// How many downloads the system has taken.
    private var system: Int { store.items.count { $0.hold == .system } }

    /// Nothing comes now, and still it isn't over.
    private func waiting(_ a: PrismCore.Activity) -> DownloadActivity.ContentState {
        let was = last ?? running(a)
        let mine = Work.mine(store.items)
        // Some go on in the system and others don't: what needs the user counts.
        let state = mine.isEmpty && system > 0 ? t("The system is downloading it") : (mine.first { $0.hold != nil } ?? mine.first)?.look().title ?? t("Paused")
        return DownloadActivity.ContentState(phase: .waiting, title: was.title, detail: state, speed: "", left: "", beams: was.beams, spoken: was.title + ", " + state)
    }

    private func show(_ state: DownloadActivity.ContentState, stale: Date?) {
        last = state
        let content = ActivityContent(state: state, staleDate: stale)
        if let id = current?.id {
            Task { await Self.update(id, content) }
            return
        }
        guard UIApplication.shared.applicationState != .background else { return }
        let look = store.settings
        do {
            current = try Shown.request(
                attributes: DownloadActivity(accent: look?.accent ?? "prism", customAccent: look?.customAccent ?? ""), content: content
            )
        } catch {
            appLog(level: "info", message: "no Live Activity: \(error)")
            quiet = true
        }
    }

    @discardableResult
    private func end(_ state: DownloadActivity.ContentState?, stays: TimeInterval = 60) -> Task<Void, Never>? {
        guard let old = current?.id else { return nil }
        current = nil
        last = nil
        return Task {
            await Self.found(old)?.end(
                state.map { ActivityContent(state: $0, staleDate: nil) }, dismissalPolicy: state == nil ? .immediate : .after(Date(timeIntervalSinceNow: stays))
            )
        }
    }

    /// An `Activity` may not go from one task to another, its ID may.
    nonisolated private static func found(_ id: String) -> Shown? { Shown.activities.first { $0.id == id } }

    nonisolated private static func update(_ id: String, _ content: ActivityContent<DownloadActivity.ContentState>) async {
        await found(id)?.update(content)
    }

    private var hide: Bool { store.settings?.mobile.notify.hideNames ?? false }

    private func running(_ a: PrismCore.Activity) -> DownloadActivity.ContentState {
        let one = a.single.flatMap { store.item($0) }
        let title = one.flatMap { hide ? nil : $0.title } ?? t("{count} downloads", ["count": a.downloading])
        let fraction = a.total.flatMap { $0 > 0 ? Double(a.done) / Double($0) : nil }
        return DownloadActivity.ContentState(
            phase: .running, title: title,
            detail: Format.line(fraction.map { Format.percent($0) }, a.total.map { Format.bytes(a.done, of: $0) } ?? Format.bytes(a.done)),
            speed: a.speed > 0 ? Format.speed(a.speed) : "",
            left: a.etaSecs.map { t("{time} left", ["time": Format.duration($0)]) } ?? "",
            beams: store.beams.map { b in
                .init(fraction: store.item(b.id)?.fraction(store.live(b.id).progress).map { ($0 * 200).rounded() / 200 }, ray: b.ray)
            },
            spoken: spokenActivity(a)
        )
    }

    private func finalState() -> DownloadActivity.ContentState? {
        guard let last else { return nil }
        // Only those that really are done; a paused one ends the activity without a word.
        let done = store.items.filter { $0.status == .completed && Double($0.finishedAt ?? 0) / 1000 > Date().timeIntervalSince1970 - 10 }
        guard let one = done.last else { return nil }
        let title = done.count == 1 && !hide ? one.title : t("{count} files downloaded", ["count": done.count])
        return DownloadActivity.ContentState(
            phase: .done, title: title, detail: t("Completed"), speed: "", left: "", beams: last.beams.map { .init(fraction: 1, ray: $0.ray) },
            spoken: title + ", " + t("Completed")
        )
    }
}
