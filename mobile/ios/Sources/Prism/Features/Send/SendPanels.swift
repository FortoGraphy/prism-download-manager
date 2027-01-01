import CoreImage.CIFilterBuiltins
import PhotosUI
import PrismCore
import PrismShared
import SwiftUI
import UniformTypeIdentifiers

/// What to send to a device; without one, what to send at all: who gets it is asked after that.
struct DevicePanel: View {
    let device: Device?
    @State private var files = false
    @State private var photos = false
    @State private var picked: [PhotosPickerItem] = []
    @State private var writing = false
    @State private var mine = false
    @State private var busy: Task<Void, Never>?
    @State private var gone = false
    @State private var problem: Problem?
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(device.map { t("Send to {device}", ["device": $0.name]) } ?? t("What do you want to send?")) {
            if let device {
                let now = SendDesk.shared.devices.first { $0.id == device.id } ?? device
                HStack(spacing: 12) {
                    IconTile(device.kind.icon)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(device.prism ? "Prism" : device.model ?? "LocalSend").type(.strong)
                        Text(device.address).type(.caption, digits: true).foregroundStyle(theme.text2)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityElement(children: .combine)
                    IconButton("star", now.favourite ? t("Remove from favourites") : t("Add to favourites"), kind: now.favourite ? .accent : .framed) {
                        await actions.attempt { try await SendDesk.shared.favourite(device, !now.favourite) }
                    }
                }
            }
            if busy != nil {
                HStack(spacing: 12) {
                    ProgressView()
                    Text(t("Getting ready…")).type(.body).frame(maxWidth: .infinity, alignment: .leading)
                    ActionButton(t("Cancel"), kind: .ghost, small: true) {
                        busy?.cancel()
                        busy = nil
                    }
                }
                .frame(minHeight: 64)
            } else {
                VStack(spacing: 0) {
                    ListRow(t("Files"), detail: t("From the Files app, whole folders too"), icon: "folder", tint: theme.type("type-document")) { files = true }.accessibilityIdentifier("send.files")
                    InsetLine()
                    ListRow(t("Photos and videos"), icon: "images", tint: theme.type("type-image")) { photos = true }
                    InsetLine()
                    ListRow(t("From your downloads"), icon: "download", tint: theme.type("type-video")) { mine = true }
                    if device != nil {
                        InsetLine()
                        ListRow(t("Text"), detail: t("A note, a link, a code… it shows up on the other device."), icon: "message", tint: theme.type("type-archive")) { writing = true }.accessibilityIdentifier("send.text")
                    }
                }
            }
            if let problem {
                HStack(alignment: .top, spacing: 10) {
                    Icon("warning", size: 19).foregroundStyle(theme.danger)
                    Text(t(problem.text)).type(.body)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .fileImporter(isPresented: $files, allowedContentTypes: [.item, .folder], allowsMultipleSelection: true) { r in
            if case .success(let urls) = r, !urls.isEmpty { prepare { try await SendFiles.open(urls) } }
            if case .failure(let e) = r { problem = Problem(e) }
        }
        .photosPicker(isPresented: $photos, selection: $picked, maxSelectionCount: 200, preferredItemEncoding: .current)
        .onChange(of: picked) { _, new in
            guard !new.isEmpty else { return }
            picked = []
            prepare { try await SendFiles.copy(new) }
        }
        .sheet(isPresented: $writing) { if let device { TextToSend(device: device) { close() } } }
        .sheet(isPresented: $mine) {
            FromDownloads { urls in
                do {
                    try await give(SendFiles.here(urls))
                    close()
                } catch {
                    problem = Problem(error)
                    mine = false
                }
            }
        }
        .onDisappear {
            gone = true
            busy?.cancel()
        }
    }

    /// First what is open over it, then itself. A panel that is still coming or going when it is
    /// told to close doesn't hear it, so it is told again.
    private func close() {
        writing = false
        mine = false
        Task {
            for _ in 0..<8 where !gone {
                try? await Task.sleep(for: .milliseconds(450))
                if !gone { dismiss() }
            }
        }
    }

    private func give(_ files: SendFiles.Held) async throws {
        if let device { try await SendDesk.shared.send(files, to: device) } else { SendDesk.shared.hold(files) }
    }

    private func prepare(_ files: @escaping @Sendable () async throws -> SendFiles.Held) {
        guard busy == nil else { return }
        problem = nil
        busy = Task {
            do {
                let held = try await files()
                if Task.isCancelled { return held.release() }
                try await give(held)
                busy = nil
                dismiss()
            } catch {
                if !Task.isCancelled { problem = Problem(error) }
                busy = nil
            }
        }
    }
}

private struct TextToSend: View {
    let device: Device
    let sent: () -> Void
    @SceneStorage("send.text") private var text = ""
    @State private var problem: Problem?

    var body: some View {
        Panel(t("Text to send"), height: .half, keep: !text.isEmpty) {
            Field(t("Text to send"), prompt: t("A note, a link, a code… it shows up on the other device."), text: $text, problem: problem.map { t($0.text) }, lines: 4...12)
                .onChange(of: text) { problem = nil }
        } footer: {
            ActionButton(t("Send to {device}", ["device": device.name]), icon: "send", wide: true) {
                do {
                    try await SendDesk.shared.send(text, to: device)
                    text = ""
                    sent()
                } catch { problem = Problem(error) }
            }
            .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityIdentifier("send.go")
        }
    }
}

/// Finished downloads that are still there.
private struct FromDownloads: View {
    let done: ([URL]) async -> Void
    @State private var picked: Set<String> = []
    @State private var search = ""
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        let all = store.listed.filter { $0.status == .completed && !$0.trashed }
        let find = SettingsSearch.plain(search)
        let shown = find.isEmpty ? all : all.filter { SettingsSearch.plain($0.fileName + " " + $0.title).contains(find) }
        Panel(t("Send from your downloads"), height: .tall, keep: !picked.isEmpty) {
            if all.isEmpty {
                EmptyState(t("Finished downloads show up here."))
            } else {
                SearchField(t("Search downloads"), text: $search)
                if shown.isEmpty { EmptyState(t("No downloads match.")) }
                LazyVStack(spacing: 0) {
                    ForEach(shown, id: \.id) { i in
                        let on = picked.contains(i.id)
                        Button { if on { picked.remove(i.id) } else { picked.insert(i.id) } } label: {
                            HStack(spacing: 12) {
                                IconTile(i.icon, tint: theme.type(i.tint))
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(i.fileName).type(.body).lineLimit(2).truncationMode(.middle).multilineTextAlignment(.leading)
                                    Text(Format.line(i.size.map { Format.bytes($0) }, i.title == i.fileName ? nil : i.title)).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(1)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                CheckMark(on: on)
                            }
                            .frame(minHeight: 60)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(PressStyle(scale: 0.99))
                        .accessibilityElement(children: .combine)
                        .accessibilityAddTraits(on ? .isSelected : [])
                    }
                }
            }
        } footer: {
            ActionButton(picked.isEmpty ? t("Send") : t("Send {count} files", ["count": picked.count]), icon: "send", wide: true) {
                let files = store.items.filter { picked.contains($0.id) }.map { URL(fileURLWithPath: $0.path) }
                await done(files)
            }
            .disabled(picked.isEmpty)
        }
    }
}

/// An address typed by hand, or from a link of another device's code.
struct DeviceAddressPanel: View {
    @State var address: String
    let found: (Device) -> Void
    @State private var problem: Problem?

    init(address: String, found: @escaping (Device) -> Void) {
        _address = State(initialValue: address)
        self.found = found
    }

    var body: some View {
        Panel(t("Add a device by its address"), keep: !address.isEmpty) {
            Text(t("The other device shows its address in its app.")).type(.body)
            Field(t("Address"), prompt: "192.168.1.20", text: $address, icon: "wifi", problem: problem.map { t($0.text) }, plain: true, keyboard: .numbersAndPunctuation, submit: .go) { Task { await add() } }
                .onChange(of: address) { problem = nil }
                .accessibilityIdentifier("send.address")
        } footer: {
            ActionButton(t("Add"), icon: "plus", wide: true) { await add() }.disabled(address.trimmingCharacters(in: .whitespaces).isEmpty)
        }
    }

    private func add() async {
        do { found(try await SendDesk.shared.add(address)) } catch { problem = Problem(error) }
    }
}

struct RenameDevicePanel: View {
    @State private var name = SendDesk.shared.status?.name ?? ""
    @State private var problem: Problem?
    @Environment(PrismStore.self) private var store
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Panel(t("Rename this device"), keep: name != SendDesk.shared.status?.name) {
            Field(t("Device name"), text: $name, problem: problem.map { t($0.text) }) { Task { await save() } }.onChange(of: name) { problem = nil }
            Text(t("Others see this name.")).type(.caption)
        } footer: {
            ActionButton(t("Save"), wide: true) { await save() }.disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
        }
    }

    private func save() async {
        do {
            try await store.set("send.alias", .text(name.trimmingCharacters(in: .whitespaces)))
            dismiss.forSure()
        } catch { problem = Problem(error) }
    }
}

/// This device's code, and the other one's through the camera.
struct CodePanel: View {
    var rename: () -> Void = {}
    let found: (Device) -> Void
    @State private var scan = false
    @State private var link: String?
    @State private var image: UIImage?
    @State private var problem: Problem?
    @State private var adding = false
    @State private var typing = false
    @Environment(\.theme) private var theme

    var body: some View {
        Panel(t("Connect with a code"), height: .tall) {
            Segments(t("Connect with a code"), [.init(false, t("Show")), .init(true, t("Scan"))], value: $scan)
            if scan { scanning } else { showing }
            if let problem {
                HStack(alignment: .top, spacing: 10) {
                    Icon("warning", size: 19).foregroundStyle(theme.danger)
                    Text(t(problem.text)).type(.body)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .task(id: SendDesk.shared.status?.addresses) {
            link = SendDesk.shared.link
            image = link.flatMap(Self.code)
        }
        .sheet(isPresented: $typing) { DeviceAddressPanel(address: "", found: found) }
    }

    @ViewBuilder private var showing: some View {
        if let image, let status = SendDesk.shared.status {
            VStack(spacing: 14) {
                // Black on white also in the dark theme: cameras read nothing else reliably.
                Image(uiImage: image).interpolation(.none).resizable().scaledToFit().frame(maxWidth: 260).padding(18)
                    .background(.white, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
                    .accessibilityLabel(t("QR code with the address {address}", ["address": status.addresses.first ?? ""]))
                Text(status.name).type(.headline)
                ForEach(status.addresses, id: \.self) { Text($0).type(.mono).selectable() }
                Text(t("Scan it in Prism on the other device, or type the address there.")).type(.caption).foregroundStyle(theme.text2).multilineTextAlignment(.center)
                VStack(spacing: 8) {
                    ActionButton(t("Add by address"), icon: "plus", kind: .secondary, wide: true) { typing = true }.accessibilityIdentifier("send.address")
                    ActionButton(t("Rename this device"), icon: "rename", kind: .secondary, wide: true) { rename() }.accessibilityIdentifier("send.rename")
                }
                .padding(.top, 6)
            }
            .frame(maxWidth: .infinity)
        } else {
            EmptyState(t("Connect to Wi-Fi first. Devices nearby then show up here."))
        }
    }

    private var scanning: some View {
        VStack(spacing: 14) {
            Scanner { text in Task { await scanned(text) } }
                .frame(maxWidth: 420)
                .frame(height: 320)
                .clipShape(RoundedRectangle(cornerRadius: 24, style: .continuous))
                .overlay { if adding { ProgressView().controlSize(.large) } }
            Text(t("Point the camera at the code on the other device: Prism Send, QR code.")).type(.caption).foregroundStyle(theme.text2).multilineTextAlignment(.center)
            ActionButton(t("Type the address instead"), icon: "rename", kind: .secondary, small: true) { typing = true }
        }
        .frame(maxWidth: .infinity)
    }

    private func scanned(_ text: String) async {
        guard !adding else { return }
        adding = true
        defer { adding = false }
        do {
            let d = try await SendDesk.shared.add(text)
            Haptics.shared.play(.completed)
            found(d)
        } catch {
            problem = Problem(error)
            // The same code would come again many times a second.
            try? await Task.sleep(for: .seconds(2))
        }
    }

    private static func code(_ text: String) -> UIImage? {
        let f = CIFilter.qrCodeGenerator()
        f.message = Data(text.utf8)
        f.correctionLevel = "M"
        guard let out = f.outputImage, let made = CIContext().createCGImage(out, from: out.extent) else { return nil }
        return UIImage(cgImage: made)
    }
}

/// Everything sent and received.
struct HistoryPanel: View {
    private struct Opened: Identifiable {
        var record: SendHistory
        var id: String { record.id }
    }

    @State private var open: Opened?
    @Environment(Notices.self) private var notices
    @Environment(\.dismiss) private var dismiss
    private let desk = SendDesk.shared

    var body: some View {
        Panel(t("History"), height: .tall) {
            if desk.records.isEmpty {
                EmptyState(t("What you send and receive shows up here."))
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(desk.records, id: \.id) { h in
                        if h.id != desk.records.first?.id { Hairline() }
                        RecordRow(record: h) { open = Opened(record: h) }
                    }
                }
                ActionButton(t("Clear history"), icon: "trash", kind: .danger, small: true) {
                    Cleared.shared.clear(.sent, t("The history is empty now. The files stay."), notices) { [desk] in desk.clearHistory() }
                }
            }
        }
        // An opened file stands under this list too, so the list goes with the record.
        .sheet(item: $open) { RecordPanel(record: $0.record) { dismiss() } }
    }
}

/// One record: its files to open and share, or its text to copy.
struct RecordPanel: View {
    let record: SendHistory
    /// One of its files is opened now.
    var opened: () -> Void = {}
    @State private var copied = false
    @State private var here: Set<String> = []
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    var body: some View {
        let h = record
        Panel(h.incoming ? t("From {device}", ["device": h.device]) : t("To {device}", ["device": h.device]), height: h.names.count > 6 ? .tall : .fit) {
            Text(Format.line(Format.date(h.at), h.text == nil ? Format.bytes(h.total) : nil, h.ok ? nil : t("Some files didn’t arrive."))).type(.caption, digits: true).foregroundStyle(theme.text2)
            if let text = h.text {
                Text(text).type(.body).frame(maxWidth: .infinity, alignment: .leading).selectable()
                    .padding(14)
                    .background(theme.control, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                ActionButton(copied ? t("Copied") : t("Copy"), icon: copied ? "check" : "copy", kind: .secondary, wide: true) {
                    UIPasteboard.general.string = text
                    copied = true
                }
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(Array(h.names.enumerated()), id: \.offset) { i, name in
                        let path = h.paths.indices.contains(i) ? h.paths[i] : nil
                        row(name, path.flatMap { here.contains($0) ? $0 : nil }, missing: path != nil && h.incoming)
                    }
                }
                let more = Int(h.fileCount) - h.names.count
                if more > 0 { Text(t("…and {count} more", ["count": more])).type(.caption).foregroundStyle(theme.text2) }
            }
        }
        .task {
            let paths = record.paths
            here = await Task.detached { Set(paths.filter { FileManager.default.fileExists(atPath: $0) }) }.value
        }
    }

    private func row(_ name: String, _ path: String?, missing: Bool) -> some View {
        let item = path.flatMap { p in store.items.first { $0.path == p && $0.status == .completed } }
        return HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(name).type(.body).lineLimit(2).truncationMode(.middle)
                if path == nil, missing { Text(t("Not there any more")).type(.caption).foregroundStyle(theme.text2) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if let item {
                IconButton("external", t("Open") + ": " + name, kind: .bare) {
                    dismiss.forSure()
                    opened()
                    actions.opening(item)
                }
            }
            if let path {
                ShareLink(item: URL(fileURLWithPath: path)) { IconPlate(icon: "share-up", kind: .bare) }.accessibilityLabel(t("Share") + ": " + name)
            }
        }
        .frame(minHeight: 52)
    }
}
