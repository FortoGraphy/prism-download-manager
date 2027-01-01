import Foundation
import Network
import PrismCore
import PrismShared
import UIKit

/// How the phone is connected, as the hero says it.
nonisolated enum Reach: Equatable, Sendable {
    case wifi, cellular, wired, offline

    var title: String {
        switch self {
        case .wifi: t("Wi-Fi")
        case .cellular: t("Mobile data")
        case .wired: t("Cable")
        case .offline: t("No connection")
        }
    }
}

/// Tells the core about the connection and the battery. The core decides what may download.
final class Monitors {
    private let store: PrismStore
    private let path = NWPathMonitor()
    /// The system has said how the phone is connected. Until then the core keeps its own caution,
    /// so what waits for Wi-Fi doesn't begin over mobile data in that moment.
    private var known = false
    private var watchers: [any NSObjectProtocol] = []
    /// One after another, so the core ends with the newest news.
    private let line = DispatchQueue(label: "prism.monitors", qos: .utility)

    init(store: PrismStore) { self.store = store }

    func start() {
        path.pathUpdateHandler = { [weak self] path in
            let (c, link) = Self.read(path)
            // In the order they came: a task for each could overtake the one before.
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.connected(c, link) } }
        }
        path.start(queue: DispatchQueue(label: "prism.path", qos: .utility))

        UIDevice.current.isBatteryMonitoringEnabled = true
        for name in [UIDevice.batteryLevelDidChangeNotification, UIDevice.batteryStateDidChangeNotification, .NSProcessInfoPowerStateDidChange] {
            watchers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.powered() }
            })
        }
    }

    /// Everything again, for a core that has just started and after the app was asleep.
    func tell() {
        if known {
            // As it is now: what changed while the app was asleep may still be on its way.
            let (c, link) = Self.read(path.currentPath)
            connected(c, link)
        }
        powered()
    }

    nonisolated private static func read(_ path: NWPath) -> (Connection, Reach) {
        let c = Connection(
            online: path.status == .satisfied,
            // A hotspot and Low Data Mode count as mobile data. iOS doesn't tell about roaming.
            metered: path.isExpensive || path.isConstrained,
            roaming: false, link: identity(path)
        )
        let link: Reach = path.status != .satisfied ? .offline
            : path.usesInterfaceType(.wifi) ? .wifi
            : path.usesInterfaceType(.cellular) ? .cellular
            : path.usesInterfaceType(.wiredEthernet) ? .wired : .wifi
        return (c, link)
    }

    /// Another Wi-Fi has another router. iOS gives neither its name nor a number.
    nonisolated private static func identity(_ path: NWPath) -> UInt64 {
        var h: UInt64 = 0xcbf2_9ce4_8422_2325
        let text = path.availableInterfaces.prefix(1).map(\.name).joined() + path.gateways.map { "\($0)" }.sorted().joined()
        for b in text.utf8 { h = (h ^ UInt64(b)) &* 0x100_0000_01b3 }
        return h
    }

    private func connected(_ c: Connection, _ link: Reach) {
        known = true
        store.take(link: link)
        send { $0.setConnection(connection: c) }
    }

    private func powered() {
        let device = UIDevice.current
        // −1: unknown, as in the simulator.
        let level = device.batteryLevel < 0 ? 1 : device.batteryLevel
        let p = Power(
            percent: UInt32((level * 100).rounded()), charging: device.batteryState != .unplugged,
            saver: ProcessInfo.processInfo.isLowPowerModeEnabled
        )
        send { $0.setPower(power: p) }
    }

    private func send(_ body: @escaping @Sendable (Core) -> Void) {
        guard let core = store.core else { return }
        line.async { body(core) }
    }
}
