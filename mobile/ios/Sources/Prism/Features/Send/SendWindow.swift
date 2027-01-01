import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The window over everything where Prism Send asks: over a film, a panel, the first start. A
/// sheet of the app itself couldn't be shown there while another one is open.
final class SendWindow {
    private var window: UIWindow?

    func show() {
        guard window == nil else { return }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        // With no window of the app yet the question stays and is shown with the next one.
        guard let scene = scenes.first(where: { $0.activationState == .foregroundActive }) ?? scenes.first else { return }
        let app = AppModel.shared
        let root = SendQuestions { [weak self] in self?.hide() }
            .environment(app)
            .environment(app.store)
            .environment(app.nav)
            .environment(app.notices)
            .environment(app.actions)
        let w = UIWindow(windowScene: scene)
        w.windowLevel = UIWindow.Level(UIWindow.Level.normal.rawValue + 1)
        w.backgroundColor = .clear
        let host = UIHostingController(rootView: root)
        host.view.backgroundColor = .clear
        w.rootViewController = host
        w.makeKeyAndVisible()
        window = w
    }

    private func hide() {
        guard let w = window else { return }
        w.isHidden = true
        window = nil
        // The keyboard belongs to the app again.
        for other in w.windowScene?.windows ?? [] where other !== w && !other.isHidden { return other.makeKeyAndVisible() }
    }
}

private struct SendQuestions: View {
    let done: () -> Void
    /// The last one stays to be seen while the sheet goes down.
    @State private var shown: SendDesk.Question?
    @Environment(PrismStore.self) private var store
    private let desk = SendDesk.shared

    var body: some View {
        let first = desk.questions.first
        GeometryReader { g in
            // One sheet for all of them: what it asks changes in place, so nothing gets lost
            // between a sheet that goes and one that comes.
            Color.clear.sheet(isPresented: Binding { first != nil } set: { if !$0, let first { closed(first) } }) {
                if let q = first ?? shown {
                    SwiftUI.Group {
                        switch q {
                        case .request(let r): RequestPanel(request: r)
                        case .pin(let p): PinPanel(pin: p)
                        case .message(let m): MessagePanel(message: m)
                        }
                    }
                    .id(q.id)
                    .environment(\.room, Room(size: g.size))
                }
            }
        }
        .prismLook(store.settings)
        .onChange(of: first, initial: true) { _, q in if let q { shown = q } }
        // The window stays until the last sheet has gone down.
        .task(id: desk.questions.isEmpty) {
            guard desk.questions.isEmpty else { return }
            try? await Task.sleep(for: .milliseconds(450))
            if !Task.isCancelled { done() }
        }
    }

    /// Closed without an answer: that is a no.
    private func closed(_ q: SendDesk.Question) {
        guard desk.questions.contains(where: { $0.id == q.id }) else { return }
        switch q {
        case .request(let r): desk.answer(r, yes: false)
        case .pin(let p): desk.answer(p, nil)
        case .message: desk.answered(q.id)
        }
    }
}

extension DeviceKind {
    var icon: String {
        switch self {
        case .phone: "phone"
        case .computer: "monitor"
        case .other: "wifi"
        }
    }
}

/// "… wants to send you files". Nothing is written before a yes.
private struct RequestPanel: View {
    let request: SendRequest
    @State private var skip: Set<String> = []
    @Environment(Notices.self) private var notices
    @Environment(\.theme) private var theme

    var body: some View {
        let r = request
        Panel(r.text ? t("{device} wants to send you a text", ["device": r.device]) : t("{device} wants to send you files", ["device": r.device]), height: r.files.count > 4 ? .half : .fit, keep: true) {
            HStack(spacing: 12) {
                IconTile(r.deviceKind.icon)
                VStack(alignment: .leading, spacing: 2) {
                    Text(r.text ? t("{count} characters", ["count": r.total]) : Format.line(t("{count} files", ["count": r.fileCount]), Format.bytes(r.total))).type(.strong, digits: true)
                    Text(r.address).type(.caption, digits: true).foregroundStyle(theme.text2)
                }
            }
            .accessibilityElement(children: .combine)
            if !r.files.isEmpty { files }
            if !r.text {
                Text(t("Saved to {folder}", ["folder": FolderTree.downloads.title(r.folder)])).type(.caption).foregroundStyle(theme.text2)
            }
            if !r.fits {
                HStack(alignment: .top, spacing: 10) {
                    Icon("warning", size: 19).foregroundStyle(theme.warning)
                    Text(t("There isn't enough space on this device.")).type(.body)
                }
                .accessibilityElement(children: .combine)
            }
            Text(t("Only accept files you expect.")).type(.caption).foregroundStyle(theme.text2)
        } footer: {
            HStack(spacing: 10) {
                ActionButton(t("Decline"), kind: .secondary, wide: true) { SendDesk.shared.answer(r, yes: false) }.accessibilityIdentifier("send.decline")
                ActionButton(all ? t("Accept") : t("Accept ({count})", ["count": Int(r.fileCount) - skip.count]), icon: "check", wide: true) {
                    SendDesk.shared.answer(r, yes: true, skip: Array(skip))
                    if !r.text {
                        notices.say(t("Receiving from {device}", ["device": r.device]), icon: "download")
                        SendDesk.shared.arrived = { [notices, said = notices.current?.id] in if let said { notices.close(said) } }
                    }
                }
                .disabled(!r.text && skip.count >= r.fileCount)
                .accessibilityIdentifier("send.accept")
            }
        }
    }

    private var all: Bool { skip.isEmpty }

    private var files: some View {
        VStack(alignment: .leading, spacing: 0) {
            LazyVStack(spacing: 0) {
                // The ids of the shown files come first and in their order.
                ForEach(Array(zip(request.fileIds, request.files)), id: \.0) { id, f in
                    let on = !skip.contains(id)
                    Button { if on { skip.insert(id) } else { skip.remove(id) } } label: {
                        HStack(spacing: 12) {
                            Icon(f.icon, size: 21).foregroundStyle(theme.type(f.tint))
                            VStack(alignment: .leading, spacing: 2) {
                                Text(f.name.short).type(.body).lineLimit(2).truncationMode(.middle).multilineTextAlignment(.leading)
                                Text(Format.bytes(f.size)).type(.caption, digits: true).foregroundStyle(theme.text2)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            if request.fileCount > 1 { CheckMark(on: on) }
                        }
                        .frame(minHeight: 52)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(PressStyle(scale: 0.99))
                    .disabled(request.fileCount == 1)
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
            let more = Int(request.fileCount) - request.files.count
            if more > 0 { Text(t("…and {count} more", ["count": more])).type(.caption).foregroundStyle(theme.text2).padding(.top, 6) }
        }
    }
}

private struct PinPanel: View {
    let pin: SendDesk.Pin
    /// A request may come before it while it is being typed.
    @Bindable private var desk = SendDesk.shared
    private var text: String { desk.typing }

    init(pin: SendDesk.Pin) { self.pin = pin }

    var body: some View {
        Panel(t("PIN for {device}", ["device": pin.device]), keep: true) {
            Text(t("{device} accepts files only with its PIN. Its owner can tell you.", ["device": pin.device])).type(.body)
            Field(t("PIN"), text: $desk.typing, problem: pin.wrong && text.isEmpty ? t("That PIN wasn’t right. Try again.") : nil, plain: true, keyboard: .numbersAndPunctuation, submit: .send) { send() }
                .accessibilityIdentifier("send.pin")
        } footer: {
            HStack(spacing: 10) {
                ActionButton(t("Cancel"), kind: .secondary, wide: true) { SendDesk.shared.answer(pin, nil) }
                ActionButton(t("Send"), icon: "send", wide: true) { send() }.disabled(text.isEmpty)
            }
        }
    }

    private func send() { if !text.isEmpty { SendDesk.shared.answer(pin, text.trimmingCharacters(in: .whitespaces)) } }
}

/// A text that came. It is only shown; what is done with it, the user says.
private struct MessagePanel: View {
    let message: SendDesk.Message
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @State private var copied = false

    var body: some View {
        Panel(t("Text from {device}", ["device": message.device]), height: message.text.count > 400 ? .half : .fit) {
            Text(message.text).type(.body).frame(maxWidth: .infinity, alignment: .leading).selectable()
                .padding(14)
                .background(theme.control, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        } footer: {
            HStack(spacing: 10) {
                ActionButton(copied ? t("Copied") : t("Copy"), icon: copied ? "check" : "copy", kind: link == nil ? .primary : .secondary, wide: true) {
                    UIPasteboard.general.string = message.text
                    copied = true
                }
                if let link {
                    ActionButton(t("Download"), icon: "download", wide: true) {
                        SendDesk.shared.answered("message." + message.id)
                        // As a link shared to Prism: it starts, and asks only when there is something to choose.
                        await actions.add(link)
                    }
                }
            }
        }
    }

    /// The whole text is one link.
    private var link: String? {
        let s = message.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.contains(where: \.isWhitespace), let u = URL(string: s), ["http", "https", "magnet"].contains(u.scheme?.lowercased() ?? "") else { return nil }
        return s
    }
}
