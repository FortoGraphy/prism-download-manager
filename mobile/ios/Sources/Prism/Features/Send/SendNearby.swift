import Foundation
import Network
import PrismShared

/// iPhones and iPads with Prism find each other through Bonjour, which needs no approval from
/// Apple as LocalSend's multicast does. It only says "I am at this address"; who is there and
/// everything else goes through the core. An address from the network is a stranger's word: only
/// one on a home network is tried.
final class SendNearby {
    enum Found: Sendable { case came(String), left(String), refused(Bool) }

    nonisolated static let type = "_prism-send._tcp"
    private nonisolated static let key = "at"

    let name: String
    let address: String
    private(set) var alive = true
    private let listener: NWListener?
    private var browser: NWBrowser?
    private var known: [NWEndpoint: String] = [:]
    private let tell: (Found) async -> Void

    /// `looks`: also look for others. Without it this iPhone can only be found.
    init(name: String, address: String, looks: Bool, tell: @escaping (Found) async -> Void) {
        (self.name, self.address, self.tell) = (name, address, tell)
        // The listener is only there to be found. The files come to the core's own port.
        listener = try? NWListener(using: .tcp)
        listener?.service = NWListener.Service(name: String(name.prefix(40)), type: Self.type, txtRecord: NWTXTRecord([Self.key: address]))
        listener?.newConnectionHandler = { $0.cancel() }
        listener?.stateUpdateHandler = { [weak self] s in if case .failed = s { Task { @MainActor in self?.alive = false } } }
        listener?.start(queue: .main)
        look(looks)
    }

    /// The devices found before stay known; who has gone meanwhile shows with the next look.
    func look(_ on: Bool) {
        guard on != (browser != nil) else { return }
        guard on else {
            browser?.cancel()
            browser = nil
            return
        }
        let b = NWBrowser(for: .bonjourWithTXTRecord(type: Self.type, domain: nil), using: .tcp)
        b.stateUpdateHandler = { [weak self] s in Task { @MainActor in await self?.browser(s) } }
        b.browseResultsChangedHandler = { [weak self] all, _ in Task { @MainActor in await self?.results(all) } }
        browser = b
        b.start(queue: .main)
    }

    func stop() {
        alive = false
        listener?.cancel()
        browser?.cancel()
    }

    private func browser(_ s: NWBrowser.State) async {
        switch s {
        case .ready: await tell(.refused(false))
        // kDNSServiceErr_PolicyDenied: the user said no to "find devices on local networks".
        case .waiting(.dns(-65570)), .failed(.dns(-65570)): await tell(.refused(true))
        case .failed: alive = false
        default: break
        }
    }

    private func results(_ all: Set<NWBrowser.Result>) async {
        guard alive else { return }
        var now: [NWEndpoint: String] = [:]
        for r in all {
            guard case .bonjour(let txt) = r.metadata, let at = txt[Self.key], at != address, Self.isHome(at) else { continue }
            now[r.endpoint] = at
        }
        let before = Set(known.values)
        known = now
        for a in before.subtracting(now.values) { await tell(.left(a)) }
        // A crowd of made-up devices must not keep the phone busy.
        for a in Set(now.values).subtracting(before).prefix(20) { await tell(.came(a)) }
    }

    /// "192.168.1.20" or "192.168.1.20:53318" from a private or link-local range.
    nonisolated static func isHome(_ text: String) -> Bool {
        let parts = text.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count <= 2, let ip = parts.first else { return false }
        if parts.count == 2 { guard let port = UInt16(parts[1]), port > 1023 else { return false } }
        let n = ip.split(separator: ".", omittingEmptySubsequences: false).map { UInt8($0) }
        guard n.count == 4, let a = n[0], let b = n[1], n[2] != nil, n[3] != nil else { return false }
        return a == 10 || (a == 172 && (16...31).contains(b)) || (a == 192 && b == 168) || (a == 169 && b == 254)
    }
}
