import Foundation
import PrismCore
import PrismShared
import SwiftUI
import UserNotifications

/// Prism Send while the app runs. It starts with its first screen and then stays on in the whole
/// app, so a request is asked about wherever the user is. What comes is only ever offered.
@Observable
final class SendDesk {
    static let shared = SendDesk()

    enum Phase: Equatable { case off, starting, on, failed(Problem) }

    struct Pin: Identifiable, Equatable {
        /// The transfer that waits for it.
        var id: String
        var device: String
        var wrong: Bool
    }

    struct Message: Identifiable, Equatable {
        var id: String
        var device: String
        var text: String
    }

    /// What has to be answered or read now, above everything else.
    enum Question: Identifiable, Equatable {
        case request(SendRequest)
        case pin(Pin)
        case message(Message)

        var id: String {
            switch self {
            case .request(let r): "request." + r.id
            case .pin(let p): "pin." + p.id
            case .message(let m): "message." + m.id
            }
        }
    }

    private(set) var phase = Phase.off
    private(set) var status: SendStatus?
    private(set) var devices: [Device] = []
    /// The newest first. Those that went well leave after a moment; the history has them.
    private(set) var transfers: [Transfer] = []
    private(set) var history: [SendHistory] = []
    /// iOS doesn't let Prism onto the home network.
    private(set) var refused = false
    private(set) var questions: [Question] = []
    /// Counts the looks around, for the rings of the radar.
    private(set) var round = 0
    /// The PIN being typed.
    var typing = ""
    /// An address from a link; the user still has to say yes to it.
    var offered: String?

    /// Takes back "Receiving from …": a small file is here sooner than that has been read.
    @ObservationIgnored var arrived: (() -> Void)?
    @ObservationIgnored private var store: PrismStore?
    @ObservationIgnored private var listening: Task<Void, Never>?
    @ObservationIgnored private var nearby: SendNearby?
    @ObservationIgnored private lazy var window = SendWindow()
    /// Files opened for a transfer or copied for it, until it is over.
    @ObservationIgnored private var held: [String: SendFiles.Held] = [:]
    /// The time the system gives after Prism was left.
    @ObservationIgnored private var work = UIBackgroundTaskIdentifier.invalid
    @ObservationIgnored private var leaving: Task<Void, Never>?

    /// The reason for the system's question about the home network was read.
    var explained: Bool {
        get { access(keyPath: \.explained); return UserDefaults.standard.bool(forKey: "send.begun") }
        set { withMutation(keyPath: \.explained) { UserDefaults.standard.set(newValue, forKey: "send.begun") } }
    }

    var active: [Transfer] { transfers.filter { !$0.over } }

    // ----- running

    /// Safe to call again: with every opening of the screen and every return to the app.
    func start(_ store: PrismStore) {
        guard explained, let core = store.core, phase != .starting else { return }
        self.store = store
        stayed()
        if !questions.isEmpty { window.show() }
        if listening == nil {
            watch()
            Task.detached(priority: .utility) { SendFiles.sweep() }
            let events = store.events()
            listening = Task { [weak self] in
                for await e in events { if case .send(let update) = e { self?.take(update) } }
            }
        }
        if phase != .on { phase = .starting }
        Task {
            let work = Task { try await core.sendStart() }
            do {
                started(try await Limit.seconds(20) { try await work.value })
            } catch {
                phase = .failed(Problem(error) ?? Problem(tk("Prism Send couldn’t start. Try again in a moment."), fix: .retry))
                // It may still come, later than the screen wanted to wait.
                if let late = try? await work.value, case .failed = phase { started(late) }
            }
        }
    }

    private func started(_ now: SendSnapshot) {
        take(.snapshot(snapshot: now))
        phase = .on
        // The core takes every start for an opened screen; this may be only a return to the app.
        if !open, let core = store?.core { Task.detached { core.sendScreen(open: false) } }
        announce()
    }

    // ----- while Prism isn't in sight

    /// The system lets an app that was left run for some seconds and then breaks its connections.
    /// So what is on its way may finish if it can, and then Prism Send ends properly; the other
    /// devices see it go instead of waiting for it. It starts again with the return.
    private func watch() {
        let center = NotificationCenter.default
        center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.left() }
        }
        center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, let store = self.store else { return }
                self.start(store)
            }
        }
    }

    /// Its screen is open, or was a moment ago. Afterwards this iPhone only listens, so that it can be
    /// found: looking for others and calling out would keep the radio of the phone awake for nothing.
    @ObservationIgnored private var looks = true
    @ObservationIgnored private var open = false
    @ObservationIgnored private var calming: Task<Void, Never>?
    static let patience = Duration.seconds(120)

    func shown(_ now: Bool) {
        calming?.cancel()
        calming = nil
        open = now
        // The core has the same patience for its own looking around.
        if let core = store?.core { Task.detached { core.sendScreen(open: now) } }
        if now { return look(true) }
        calming = Task { [weak self] in
            repeat {
                try? await Task.sleep(for: Self.patience)
                guard !Task.isCancelled, let self else { return }
                if active.isEmpty, questions.isEmpty { return look(false) }
            } while true
        }
    }

    private func look(_ now: Bool) {
        looks = now
        nearby?.look(now)
    }

    private func left() {
        guard phase == .on, work == .invalid else { return }
        work = UIApplication.shared.beginBackgroundTask(withName: "prism.send") { [weak self] in self?.end() }
        leaving = Task { [weak self] in
            // Picking a photo in another app also hides Prism for a moment.
            var quiet = 0
            while quiet < 10 {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self else { return }
                quiet = self.active.isEmpty && self.questions.isEmpty ? quiet + 1 : 0
            }
            self?.end()
        }
    }

    private func stayed() {
        leaving?.cancel()
        leaving = nil
        if work != .invalid { UIApplication.shared.endBackgroundTask(work) }
        work = .invalid
    }

    private func end() {
        leaving?.cancel()
        leaving = nil
        let mine = work
        work = .invalid
        nearby?.stop()
        nearby = nil
        if let t = active.first { notify("send.cut", tk("Sending with {device} stopped, because Prism was closed. Open Prism and send the rest again."), t.device) }
        phase = .off
        ScreenLight.sending = false
        let core = store?.core
        Task {
            await Task.detached { await core?.sendStop() }.value
            if mine != .invalid { UIApplication.shared.endBackgroundTask(mine) }
        }
    }

    func refresh() {
        guard let core = store?.core else { return }
        round += 1
        if phase != .on { return store.map { start($0) } ?? () }
        Task.detached { core.sendRefresh() }
        nearby?.stop()
        nearby = nil
        announce()
    }

    /// Two iPhones find each other through the system; computers are found by the core.
    private func announce() {
        guard let status, let address = status.addresses.first else {
            nearby?.stop()
            nearby = nil
            return
        }
        if let nearby, nearby.name == status.name, nearby.address == address, nearby.alive { return }
        nearby?.stop()
        nearby = SendNearby(name: status.name, address: address, looks: looks) { [weak self] found in
            switch found {
            case .came(let address): await self?.met(address)
            case .left(let address): await self?.gone(address)
            case .refused(let no): self?.refused = no
            }
        }
    }

    /// Found by the system. A device of the same address that is there already stays as it is.
    private func met(_ address: String) async {
        guard let core = store?.core, !devices.contains(where: { $0.address == address }), status?.addresses.contains(address) == false else { return }
        if let d = try? await Limit.seconds(8, { try await core.sendAddDevice(address: address) }) { met[address] = d.id }
    }

    @ObservationIgnored private var met: [String: String] = [:]

    private func gone(_ address: String) async {
        guard let core = store?.core, let id = met.removeValue(forKey: address) else { return }
        await Task.detached { core.sendForgetDevice(id: id) }.value
    }

    // ----- what the core says

    private func take(_ u: SendUpdate) {
        switch u {
        case .snapshot(let s):
            status = s.status
            devices = s.devices
            history = s.history
            transfers = s.transfers.filter { !$0.over || transfers.map(\.id).contains($0.id) }.sorted { $0.startedAt > $1.startedAt }
            s.transfers.filter(\.over).forEach { release($0.id) }
            questions.removeAll { if case .request(let r) = $0 { r.id != s.request?.id } else { false } }
            if let r = s.request, !shows(r) { ask(.request(r)) }
        case .status(let s):
            status = s
            if phase == .on { announce() }
        case .devices(let d): devices = d
        case .request(let r):
            if shows(r) { return }
            ask(.request(r))
            Haptics.shared.play(.added)
            notify("send.request", r.text ? tk("{device} wants to send you a text") : tk("{device} wants to send you files"), r.device)
        case .requestClosed(let id):
            answered("request." + id)
            UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["send.request"])
        case .message(let id, let device, let text):
            ask(.message(Message(id: id, device: device, text: text)))
            notify("send.message", tk("Text from {device}"), device)
        case .transfer(let t): take(t)
        case .received: break
        case .needPin(let transfer, let device, let wrong):
            answered("pin." + transfer)
            ask(.pin(Pin(id: transfer, device: device, wrong: wrong)))
        case .history(let h): history = h
        }
    }

    private func take(_ t: Transfer) {
        let before = transfers.first { $0.id == t.id }
        if let i = transfers.firstIndex(where: { $0.id == t.id }) { transfers[i] = t } else { transfers.insert(t, at: 0) }
        // The screen going dark would let the system stop Prism in the middle.
        ScreenLight.sending = !active.isEmpty
        guard t.over, before?.over != true else { return }
        release(t.id)
        answered("pin." + t.id)
        if t.incoming {
            arrived?()
            arrived = nil
        }
        switch t.state {
        case .done:
            Haptics.shared.play(.completed)
            if t.incoming {
                if let s = store?.settings?.sounds, s.enabled, s.onComplete { Sounds.shared.play("complete", s) }
                if t.text == nil { notify("send." + t.id, tk("Files from {device} are here"), t.device) }
            }
            Task {
                try? await Task.sleep(for: .seconds(5))
                withAnimation(.easeOut(duration: 0.25)) { transfers.removeAll { $0.id == t.id } }
            }
        case .cancelled: transfers.removeAll { $0.id == t.id }
        default: break
        }
    }

    /// Only while Prism isn't on the screen; there the screen says it.
    private func notify(_ id: String, _ key: String, _ device: String) {
        guard let s = store?.settings, s.notifications, s.mobile.notify.send, UIApplication.shared.applicationState != .active else { return }
        let content = UNMutableNotificationContent()
        content.title = t("Prism Send")
        content.body = t(key: key, ["device": s.mobile.notify.hideNames ? t("Another device") : device])
        content.threadIdentifier = "send"
        content.userInfo = ["link": "prism://send"]
        content.sound = s.sounds.enabled ? .default : nil
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { _ in }
    }

    // ----- questions

    private func ask(_ q: Question) {
        questions.removeAll { $0.id == q.id }
        // A request can't wait for long, so it is asked first.
        if case .request = q { questions.insert(q, at: 0) } else { questions.append(q) }
        window.show()
    }

    /// A text isn't kept anywhere, so it is shown and nothing is asked before. A very long one asks.
    private func shows(_ r: SendRequest) -> Bool {
        guard r.text, r.total <= 100_000 else { return false }
        answer(r, yes: true)
        return true
    }

    func answered(_ id: String) {
        questions.removeAll { $0.id == id }
    }

    func answer(_ r: SendRequest, yes: Bool, skip: [String] = []) {
        answered("request." + r.id)
        guard let core = store?.core else { return }
        Task.detached { core.sendAnswer(id: r.id, accept: yes, skip: skip) }
    }

    func answer(_ p: Pin, _ pin: String?) {
        typing = ""
        answered("pin." + p.id)
        guard let core = store?.core else { return }
        Task.detached { core.sendPin(transfer: p.id, pin: pin) }
    }

    // ----- what the user does

    /// Picked before it was said who gets them.
    private(set) var picked: SendFiles.Held?

    func hold(_ files: SendFiles.Held?) {
        picked?.release()
        picked = files
    }

    func take() -> SendFiles.Held? {
        defer { picked = nil }
        return picked
    }

    /// `keeps`: they are still offered when it fails, so they must still be there.
    func send(_ what: SendFiles.Held, to device: Device, keeps: Bool = false) async throws {
        guard let core = store?.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
        let items = what.files.map { Sending.path(path: $0.path) }
        do {
            let ids = try await Task.detached { try core.sendItems(devices: [device.id], items: items) }.value
            for id in ids { held[id] = what }
        } catch {
            if !keeps { what.release() }
            throw error
        }
    }

    func send(_ text: String, to device: Device) async throws {
        guard let core = store?.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
        _ = try await Task.detached { try core.sendItems(devices: [device.id], items: [.text(text: text)]) }.value
    }

    func stop(_ t: Transfer) async {
        if t.over { transfers.removeAll { $0.id == t.id } } else { await store?.core?.sendCancel(transfer: t.id) }
    }

    func add(_ address: String) async throws -> Device {
        guard let core = store?.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
        return try await Limit.seconds(15) {
            // From a QR code or typed; the core knows both forms.
            let plain = (try? core.sendAddressOf(scanned: address)) ?? address
            return try await core.sendAddDevice(address: plain)
        }
    }

    func favourite(_ d: Device, _ on: Bool) async throws {
        guard let core = store?.core else { return }
        try await Task.detached { try core.sendSetFavourite(id: d.id, on: on) }.value
    }

    func forget(_ d: Device) {
        guard let core = store?.core else { return }
        devices.removeAll { $0.id == d.id }
        Task.detached { core.sendForgetDevice(id: d.id) }
    }

    /// The history as the screens show it: empty while a clearing can still be undone.
    var records: [SendHistory] { Cleared.shared.hidden.contains(.sent) ? [] : history }

    func clearHistory() {
        guard let core = store?.core else { return }
        history = []
        Task.detached { core.sendClearHistory() }
    }

    var link: String? { store?.core?.sendLink() }

    private func release(_ id: String) { held.removeValue(forKey: id)?.release() }
}
