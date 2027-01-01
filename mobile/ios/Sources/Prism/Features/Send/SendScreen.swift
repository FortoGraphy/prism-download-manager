import PhotosUI
import PrismCore
import PrismShared
import SwiftUI

/// Prism Send. Files another part of the app or another app gave us wait in `nav.given`.
struct SendScreen: View {
    @Environment(Navigation.self) private var nav
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.room) private var room
    @Environment(\.calm) private var calm
    @Environment(\.dynamicTypeSize) private var size
    @Environment(\.scenePhase) private var phase
    @State private var open: SendPanel?
    private let desk = SendDesk.shared

    private struct Turn: Equatable {
        var here: Bool
        var ready: Bool
        var explained: Bool
        var link: Reach
    }

    var body: some View {
        Screen(width: room.kind == .wide ? 1100 : 760) {
            ScreenHeader(t("Prism Send")) {
                HStack(spacing: 8) {
                    if desk.explained {
                        Button { open = .code } label: {
                            HStack(spacing: 8) {
                                CodeGlyph()
                                if !size.isAccessibilitySize { Text(t("My code")).type(.label, most: 1.3).fontWeight(.semibold).lineLimit(1).fixedSize() }
                            }
                            .foregroundStyle(theme.text)
                            .padding(.horizontal, 14)
                            .frame(height: 44)
                            .glassCapsule(.control)
                            .contentShape(Capsule())
                        }
                        .buttonStyle(PressStyle())
                        .accessibilityLabel(t("My code"))
                        .accessibilityIdentifier("send.code")
                    }
                    if room.kind == .narrow { IconButton("settings", t("Settings")) { nav.go(.settings) }.accessibilityIdentifier("settings") }
                }
            }
        } content: {
            if !desk.explained {
                First { desk.explained = true }
            } else if room.kind == .wide {
                HStack(alignment: .top, spacing: 28) {
                    VStack(alignment: .leading, spacing: 0) { Part { around } }.frame(maxWidth: 480)
                    VStack(alignment: .leading, spacing: 0) { Part { below } }.frame(maxWidth: .infinity)
                }
            } else {
                Part { around }
                Part { below }
            }
        }
        .sheet(item: $open) { panel in
            switch panel {
            case .device(let d): DevicePanel(device: d)
            case .code: CodePanel(rename: { open = .rename }) { device in open = .device(device) }
            case .files: DevicePanel(device: nil)
            case .address(let a): DeviceAddressPanel(address: a) { device in open = .device(device) }
            case .rename: RenameDevicePanel()
            case .record(let h): RecordPanel(record: h)
            case .history: HistoryPanel()
            }
        }
        // A link can lead to another screen; a sheet of this one doesn't stay over it.
        .onChange(of: nav.tab) { _, tab in if tab != .send { open = nil } }
        .onChange(of: nav.tab == .send, initial: true) { desk.shown($1) }
        // Again after a return to the app, on another network, and with a slow start of the core.
        .task(id: Turn(here: phase == .active, ready: store.phase == .ready, explained: desk.explained, link: store.link)) {
            if phase == .active, store.phase == .ready { desk.start(store) }
        }
        .onChange(of: desk.offered, initial: true) { _, address in
            guard let address else { return }
            desk.offered = nil
            open = .address(address)
        }
    }

    // ----- this device and those around it

    @ViewBuilder private var around: some View {
        let big = size.isAccessibilitySize
        if case .failed(let p) = desk.phase {
            ProblemState(problem: p) { _ in desk.start(store) }.padding(.vertical, 40)
        } else if let p = desk.status?.problem {
            Card {
                VStack(alignment: .leading, spacing: 12) {
                    HStack(alignment: .top, spacing: 12) {
                        Icon("wifi", size: 24).foregroundStyle(theme.warning)
                        Text(t(p)).type(.body)
                    }
                    FlowRow {
                        ActionButton(t("Try again"), icon: "retry", kind: .secondary, small: true) { desk.refresh() }
                        ActionButton(t("Open settings"), icon: "external", kind: .ghost, small: true) { Self.system() }
                    }
                }
            }
        } else {
            if !big {
                Radar(devices: desk.devices, transfers: desk.active, looking: desk.phase == .on, round: desk.round) { pick($0) }
                me.multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.top, 10)
            } else {
                me.padding(.bottom, 14)
            }
            if desk.refused { refused }
            let rest = big ? desk.devices : Array(desk.devices.dropFirst(Radar.most))
            if !rest.isEmpty {
                Card(padding: 0) {
                    VStack(spacing: 0) {
                        ForEach(rest, id: \.id) { d in
                            if d.id != rest.first?.id { SettingRule() }
                            ListRow(d.name, detail: Format.line(d.model, d.address), icon: d.kind.icon) { pick(d) }
                                .padding(.horizontal, 16)
                                .deviceMenu(d)
                                .accessibilityIdentifier("send.device.\(d.id)")
                        }
                    }
                }
                .padding(.top, 12)
            }
        }
    }

    private var me: some View {
        VStack(alignment: size.isAccessibilitySize ? .leading : .center, spacing: 2) {
            Text(desk.status?.name ?? t("Starting…")).type(.strong).lineLimit(2)
            Text(desk.status == nil ? "" : t("This is how others see you")).type(.caption).foregroundStyle(theme.text2)
        }
        .accessibilityElement(children: .combine)
    }

    private var refused: some View {
        Card {
            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .top, spacing: 12) {
                    Icon("warning", size: 21).foregroundStyle(theme.warning)
                    Text(t("Prism isn't allowed to use the local network, so it can't see other devices. Allow Local Network for Prism in the system's settings.")).type(.body)
                }
                ActionButton(t("Open system settings"), icon: "external", kind: .secondary, small: true) { Self.system() }
            }
        }
    }

    // ----- what is going on

    @ViewBuilder private var below: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(desk.transfers, id: \.id) { TransferCard(transfer: $0).transition(Moves.from(.bottom, calm)) }
            if waits { given }
            if desk.phase != .off, desk.status?.problem == nil {
                if !waits {
                    // With one device around there is nobody to choose from.
                    ActionButton(t("Send files"), icon: "send", wide: true) { open = desk.devices.count == 1 ? .device(desk.devices[0]) : .files }.accessibilityIdentifier("send.pick")
                }
                if desk.transfers.isEmpty, !waits { hint }
            }
        }
        .animation(Moves.change(calm), value: desk.transfers.map(\.id))
        .padding(.top, 14)
        if !desk.records.isEmpty {
            SectionHeader(t("Recent")) { ActionButton(t("Show all"), kind: .ghost, small: true) { open = .history } }
            Card(padding: 0) {
                VStack(spacing: 0) {
                    ForEach(desk.records.prefix(5), id: \.id) { h in
                        if h.id != desk.records.first?.id { SettingRule() }
                        RecordRow(record: h) { open = .record(h) }.padding(.horizontal, 16)
                    }
                }
            }
        }
    }

    private var hint: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(desk.devices.isEmpty
                ? t("Open Prism Send on the other device. Without Prism it can use the free LocalSend app. Both need the same Wi-Fi.")
                : t("Everything travels encrypted, straight between the two devices, never through the internet."))
            Text(t("Others see this device from the moment you open Prism Send until you leave Prism."))
            if desk.devices.isEmpty { ActionButton(t("Look again"), icon: "retry", kind: .ghost, small: true) { desk.refresh() }.padding(.leading, -12) }
        }
        .type(.caption)
        .foregroundStyle(theme.text2)
        .padding(.horizontal, 4)
        .padding(.top, 2)
    }

    /// Files wait for somebody to be sent to.
    private var waits: Bool { !nav.given.isEmpty || desk.picked != nil }

    private var given: some View {
        Card {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(t("Who should get it?")).type(.headline)
                        let files = nav.given.isEmpty ? desk.picked?.files ?? [] : nav.given
                        Text(Format.line(t("{count} files", ["count": files.count]), files.first?.lastPathComponent)).type(.caption).foregroundStyle(theme.text2).lineLimit(2).truncationMode(.middle)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityElement(children: .combine)
                    ActionButton(t("Cancel"), kind: .ghost, small: true) {
                        SendFiles.here(nav.given).release()
                        nav.given = []
                        desk.hold(nil)
                    }
                }
                if desk.devices.isEmpty {
                    Text(t("Looking for devices…")).type(.body).foregroundStyle(theme.text2)
                } else {
                    FlowRow { ForEach(desk.devices, id: \.id) { d in ActionButton(d.name, icon: d.kind.icon, kind: .secondary, small: true) { await give(d) } } }
                }
            }
        }
    }

    private func pick(_ d: Device) {
        if waits { Task { await give(d) } } else { open = .device(d) }
    }

    private func give(_ d: Device) async {
        if nav.given.isEmpty, let held = desk.take() {
            // Sending that fails lets them go, so they are picked again.
            await actions.attempt { try await desk.send(held, to: d) }
            return
        }
        let files = nav.given
        guard !files.isEmpty else { return }
        nav.given = []
        if !(await actions.attempt { try await desk.send(SendFiles.here(files), to: d, keeps: true) }) { nav.given = files }
    }

    static func system() {
        if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
    }
}

enum SendPanel: Identifiable {
    case device(Device), files, code, address(String), rename, record(SendHistory), history

    var id: String {
        switch self {
        case .device(let d): "device." + d.id
        case .files: "files"
        case .code: "code"
        case .address: "address"
        case .rename: "rename"
        case .record(let h): "record." + h.id
        case .history: "history"
        }
    }
}

/// What Prism Send is and why iOS is about to ask, before it asks.
private struct First: View {
    let go: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            IntroBody(intro: .send, named: true)
            ActionButton(t("Look for devices"), icon: "send", wide: true) { go() }.accessibilityIdentifier("send.begin").padding(.top, 20)
            Text(t("The system will ask whether Prism may look for devices on your local network. Without it, Prism can't see them, nor they Prism."))
                .type(.caption).foregroundStyle(theme.text2).multilineTextAlignment(.center).padding(.top, 14).padding(.horizontal, 8)
        }
        .frame(maxWidth: 460)
        .frame(maxWidth: .infinity)
    }
}

/// One transfer: who, how far, how fast, and a way to end it.
private struct TransferCard: View {
    let transfer: Transfer
    @Environment(\.theme) private var theme

    var body: some View {
        let x = transfer
        Card {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 12) {
                    IconTile(x.over ? (x.state == .done ? "check" : "warning") : x.incoming ? "download" : "send", tint: x.over ? (x.state == .done ? theme.success : theme.warning) : nil)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(x.incoming ? t("From {device}", ["device": x.device]) : t("To {device}", ["device": x.device])).type(.strong).lineLimit(2)
                        Text(what).type(.caption).foregroundStyle(theme.text2).lineLimit(1).truncationMode(.middle)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if x.state == .sending, x.total > 0 { Text(Format.percent(fraction)).type(.strong, digits: true) }
                    IconButton("close", x.over ? t("Dismiss") : t("Stop"), kind: .bare) { await SendDesk.shared.stop(x) }.padding(.trailing, -8)
                }
                if !x.over { ProgressBeam(fraction: x.state == .sending ? fraction : nil, height: 6) }
                Text(state).type(.caption, digits: true).foregroundStyle(x.over && x.state != .done ? theme.danger : theme.text2)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("send.transfer")
    }

    private var fraction: Double { transfer.total == 0 ? 0 : min(1, Double(transfer.done) / Double(transfer.total)) }

    private var what: String {
        if transfer.text != nil { return t("Text") }
        return transfer.fileCount == 1 ? transfer.files.first?.name ?? "" : Format.line(t("{count} files", ["count": transfer.fileCount]), transfer.files.first?.name)
    }

    private var state: String {
        let x = transfer
        if let p = x.problem { return t(p) }
        return switch x.state {
        case .preparing: t("Getting ready…")
        case .waiting: t("Waiting for {device} to accept…", ["device": x.device])
        case .needPin: t("{device} asks for a PIN.", ["device": x.device])
        case .sending: Format.line("\(Format.bytes(x.done)) / \(Format.bytes(x.total))", x.speed > 0 ? Format.speed(x.speed) : nil, x.speed > 0 ? Format.duration((x.total - min(x.done, x.total)) / x.speed) : nil)
        case .done: x.incoming ? t("Received") : t("Sent")
        case .partial: t("Some files didn’t arrive.")
        case .declined: t("{device} declined.", ["device": x.device])
        case .busy: t("{device} is busy with another transfer. Try again in a moment.", ["device": x.device])
        case .failed: t("Something went wrong.")
        case .cancelled: t("Cancelled")
        }
    }
}

struct RecordRow: View {
    let record: SendHistory
    let action: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        let h = record
        ListRow(
            h.incoming ? t("From {device}", ["device": h.device]) : t("To {device}", ["device": h.device]),
            detail: Format.line(h.text.map { String($0.prefix(80)) } ?? (h.fileCount == 1 ? h.names.first : t("{count} files", ["count": h.fileCount])), Format.ago(h.at)), action: action
        ) {
            IconTile(h.ok ? (h.text != nil ? "message" : h.incoming ? "download" : "send") : "warning", tint: h.ok ? theme.text2 : theme.warning)
        } trailing: {
            Chevron()
        }
    }
}

/// Long press on a device.
extension View {
    func deviceMenu(_ d: Device) -> some View { modifier(DeviceMenu(device: d)) }
}

private struct DeviceMenu: ViewModifier {
    let device: Device
    @Environment(Actions.self) private var actions

    func body(content: Content) -> some View {
        content
            .contextMenu {
                MenuItem(device.favourite ? t("Remove from favourites") : t("Add to favourites"), icon: "star") { favourite() }
                if device.manual { MenuItem(t("Remove"), icon: "trash", role: .destructive) { SendDesk.shared.forget(device) } }
            }
            .accessibilityAction(named: Text(device.favourite ? t("Remove from favourites") : t("Add to favourites"))) { favourite() }
    }

    private func favourite() {
        Task { await actions.attempt { try await SendDesk.shared.favourite(device, !device.favourite) } }
    }
}
