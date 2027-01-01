import Foundation
import PrismCore
import PrismShared
import UIKit
import UserNotifications

/// Notifications. They are only for the time Prism isn't on the screen; there the screen itself
/// says what happened.
final class Notifier: NSObject, UNUserNotificationCenterDelegate {
    private let store: PrismStore
    /// The user tapped one: the download or the shared entry it is about.
    var tapped: (PrismLink) -> Void = { _ in }
    /// Set to ask for the permission, with the reason, at the first download. False when there was no
    /// moment for the question.
    var asking: () async -> Bool = { false }
    private var asks = false

    init(store: PrismStore) {
        self.store = store
        super.init()
        UNUserNotificationCenter.current().delegate = self
    }

    private var center: UNUserNotificationCenter { .current() }

    /// The first download is the moment to ask, not the first start.
    func firstDownload() {
        guard !asks, store.settings?.notifications ?? true, !UserDefaults.standard.bool(forKey: "askedNotifications") else { return }
        asks = true
        Task {
            defer { asks = false }
            guard await center.notificationSettings().authorizationStatus == .notDetermined else { return }
            // Only what the user has seen counts: with a video on the screen the next download asks.
            if await asking() { UserDefaults.standard.set(true, forKey: "askedNotifications") }
        }
    }

    /// From a button.
    func allowed() { Task { await allow() } }

    func allow() async { _ = try? await center.requestAuthorization(options: [.alert, .sound, .badge]) }

    enum Permission { case unasked, refused, given }

    /// Refused: only the system's own settings can change that. Unasked: they know nothing about Prism yet.
    var permission: Permission {
        get async {
            switch await center.notificationSettings().authorizationStatus {
            case .notDetermined: .unasked
            case .denied: .refused
            default: .given
            }
        }
    }

    func hear(_ event: Event) {
        guard let s = store.settings, s.notifications else { return }
        let n = s.mobile.notify
        switch event {
        case .completed(let item) where n.completed:
            say(item.id, t("Download finished"), n.hideNames ? "" : item.title, link: .item(item.id), thread: "done", sound: .complete)
        case .failed(let item) where n.failed:
            let why = item.error.map { t($0) } ?? t("Failed")
            say(item.id, t("A download failed"), n.hideNames ? why : "\(item.title)\n\(why)", link: .item(item.id), thread: "done", sound: .failed)
        case .queueFinished(let name) where n.queue:
            say("queue." + name, t("The queue is finished"), displayName(name), link: .downloads, thread: "queue", sound: .queue)
        case .mobileDataQuestion(let ids, let size) where n.waiting && !ids.isEmpty:
            let what = n.hideNames ? nil : ids.first.flatMap { store.item($0)?.title }
            say(
                "metered", t("Waiting for Wi-Fi"), Format.line(what, size.map { Format.bytes($0) }), link: ids.first.map { .item($0) } ?? .downloads,
                thread: "wait"
            )
        default: break
        }
    }

    /// Prism can't go on behind other apps: once for every leaving (`Stay`), without a sound. `late`: how
    /// many files the system goes on with, which it got too late to hurry.
    func paused(_ why: Stay.Reason, _ items: [Item], late: Int) {
        guard let s = store.settings, s.notifications, s.mobile.notify.waiting else { return }
        // Asked about mobile data already; that says the same.
        if why == .wifi, store.mobileData != nil { return }
        guard let (title, body) = Self.words(why, items.map(\.title), late: late, hide: s.mobile.notify.hideNames) else { return }
        say(Self.pausedID, title, body, link: items.count == 1 ? .item(items[0].id) : .downloads, thread: "wait", quiet: true)
    }

    /// What stopped is done after all.
    func unpaused() { center.removeDeliveredNotifications(withIdentifiers: [Self.pausedID]) }

    private static let pausedID = "paused"

    /// nil when nothing worth a word has stopped.
    static func words(_ why: Stay.Reason, _ names: [String], late: Int, hide: Bool) -> (title: String, body: String)? {
        guard !names.isEmpty else {
            return late == 0 ? nil : (t("The system goes on with the download"), t("It may wait for Wi-Fi and a charger. Open Prism and it goes on at once."))
        }
        let what = names.count > 1 ? t("{count} downloads", ["count": names.count]) : hide ? nil : names[0]
        let (title, next) = words(why)
        return (title, [what, next].compactMap(\.self).joined(separator: "\n"))
    }

    /// What stopped it and what helps, the same on the lock screen and in the notification.
    static func words(_ why: Stay.Reason) -> (title: String, next: String) {
        switch why {
        case .offline: (t("Waiting for a connection"), t("When you are online again, open Prism and it goes on."))
        case .wifi: (t("Waiting for Wi-Fi"), t("When you are on Wi-Fi, open Prism and it goes on."))
        case .power: (t("Waiting because of the battery"), t("When it is charging, open Prism and it goes on."))
        case .still: (t("Nothing is coming any more"), t("Open Prism and it tries again."))
        case .system, .done, .handed: (Background.paused, t("Open Prism and it goes on."))
        }
    }

    private func say(_ id: String, _ title: String, _ body: String, link: PrismLink, thread: String, sound: SoundKind? = nil, quiet: Bool = false) {
        guard UIApplication.shared.applicationState != .active else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.threadIdentifier = thread
        content.userInfo = ["link": link.url?.absoluteString ?? ""]
        // One of Prism's own, or the system's when the notification isn't about one of those moments.
        if let sound {
            content.sound = Sounds.notification(sound, store.settings?.sounds)
        } else if !quiet, store.settings?.sounds.enabled ?? true {
            content.sound = .default
        }
        center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { _ in }
    }

    /// Back on the screen, and something had stopped meanwhile: one line, also when a notification said
    /// so, because that is easily missed. Whoever was never asked about notifications (nobody could tell them)
    /// gets a button beside it, once.
    func stood(_ why: Stay.Reason, _ notices: Notices) async {
        let text = why == .still ? t("Nothing was coming, so the download stopped. Prism is trying again.") : t("The download stood still while you were away. Now it goes on.")
        let asked = "offeredAfterStop"
        guard UIApplication.shared.applicationState == .active else { return }
        guard store.settings?.notifications ?? true, !UserDefaults.standard.bool(forKey: asked), await permission == .unasked else {
            return notices.say(text, icon: "info", tone: .info)
        }
        UserDefaults.standard.set(true, forKey: asked)
        notices.offer(text, button: t("Tell me next time")) { [weak self] in await self?.allow() }
    }

    /// The screen shows it already.
    func clear() {
        center.removeAllDeliveredNotifications()
    }

    // With the system's callback on purpose, not as `async` methods: Swift would call it on a thread of
    // its own, UIKit touches the screen in it, and that ends the app
    // (https://developer.apple.com/forums/thread/709563).

    nonisolated func userNotificationCenter(_: UNUserNotificationCenter, willPresent _: UNNotification, withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void) {
        nonisolated(unsafe) let done = done
        OnMain.run { done([]) }
    }

    nonisolated func userNotificationCenter(_: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler done: @escaping () -> Void) {
        let info = response.notification.request.content.userInfo
        let inbox = info["inbox"] as? String
        let link = inbox.map { PrismLink.inbox($0) } ?? (info["link"] as? String).flatMap { URL(string: $0) }.flatMap { PrismLink($0) }
        nonisolated(unsafe) let done = done
        OnMain.run { [self] in
            if let link { tapped(link) }
            done()
        }
    }
}
