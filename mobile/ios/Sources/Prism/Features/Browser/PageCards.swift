import PrismCore
import PrismShared
import SwiftUI

/// Stands where the page would be when it can't be loaded.
struct ErrorPage: View {
    let browser: BrowserModel
    let failure: PageFailure
    @Environment(\.theme) private var theme
    @State private var open = false

    var body: some View {
        PageMessage(icon: failure.icon, color: theme.warning, title: failure.title, text: failure.text) {
            VStack(spacing: 6) {
                ActionButton(t("Try again"), icon: "retry", small: true) { browser.reload() }
                // Such an address seldom begins to work, so the way back stands here too.
                if failure.code != nil {
                    ActionButton(t("Back"), kind: .secondary, small: true) { browser.back() }
                }
                if let plain = failure.plain {
                    ActionButton(t("Open without encryption"), kind: .secondary, small: true) { browser.openPlain(plain) }
                }
                if let detail = failure.detail {
                    if open {
                        Text(verbatim: "\(failure.url)\n\(detail)").type(.mono).foregroundStyle(theme.text2).multilineTextAlignment(.center).selectable()
                    } else {
                        ActionButton(t("Details"), kind: .ghost, small: true) { open = true }
                    }
                }
            }
        }
    }
}

struct CrashPage: View {
    let browser: BrowserModel
    @Environment(\.theme) private var theme

    var body: some View {
        PageMessage(icon: "warning", color: theme.warning, title: t("The page crashed"), text: t("The rest of Prism goes on. Load the page again.")) {
            ActionButton(t("Load again"), icon: "retry", small: true) { browser.reload() }
        }
    }
}

struct PageMessage<Buttons: View>: View {
    let icon: String
    let color: Color
    let title: String
    let text: String
    @ViewBuilder let buttons: Buttons
    @Environment(\.theme) private var theme

    var body: some View {
        GeometryReader { g in
        ScrollView {
            VStack(spacing: 16) {
                Icon(icon, size: 44, grows: false).foregroundStyle(color)
                VStack(spacing: 8) {
                    Text(title).type(.title2).accessibilityAddTraits(.isHeader)
                    Text(text).type(.body).foregroundStyle(theme.text2)
                }
                .multilineTextAlignment(.center)
                buttons.padding(.top, 4)
            }
            .padding(.horizontal, 28)
            // Between the address and the bar.
            .padding(.top, 90)
            .padding(.bottom, 110)
            .frame(maxWidth: 440)
            .frame(maxWidth: .infinity, minHeight: g.size.height)
        }
        }
        .background(theme.canvas)
    }
}

/// Over private pages while Prism isn't on the screen.
struct PrivateCover: View {
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack {
            Backdrop().underBars()
            VStack(spacing: 14) {
                Icon("eye-off", size: 40, grows: false).foregroundStyle(theme.text3)
                Text(t("Private tab")).type(.headline).foregroundStyle(theme.text2)
            }
        }
        .ignoresSafeArea()
    }
}

/// A question of the page. It covers the page and nothing else: the tab can be left with it.
struct AskCard: View {
    let ask: PageAsk
    /// `silence`: the page's dialogs are to be stopped.
    let answer: (PageAsk.Answer, _ silence: Bool) -> Void
    @Environment(\.theme) private var theme
    @Environment(\.room) private var room
    @Environment(PrismStore.self) private var store
    @State private var text = ""
    @State private var password = ""
    @State private var silence = false

    var body: some View {
        ZStack {
            Color.black.opacity(0.42).ignoresSafeArea().underBars().contentShape(Rectangle()).onTapGesture {}.accessibilityHidden(true)
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    VStack(alignment: .leading, spacing: 5) {
                        Text(title).type(.headline).accessibilityAddTraits(.isHeader)
                        if let detail { Text(detail).type(.body).foregroundStyle(theme.text2).selectable() }
                    }
                    if case .files(let all) = ask.kind { WishList(all: all) }
                    inputs
                    if ask.often {
                        Toggle(isOn: $silence) { Text(t("Don't let this page ask again")).type(.label) }.toggleStyle(.prism)
                    }
                    buttons
                }
                .padding(18)
                .surface(.card)
                .background(theme.overlay, in: shape)
                .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
                .shadow(color: .black.opacity(theme.lightweight ? 0 : 0.4), radius: 24, y: 10)
                .frame(maxWidth: 420)
                .padding(low ? 12 : 20)
                .padding(.bottom, low ? room.bar : 0)
                .frame(maxWidth: .infinity)
            }
            .scrollBounceBehavior(.basedOnSize)
            .defaultScrollAnchor(low ? .bottom : .center)
        }
        .onAppear { if case .prompt(_, let was) = ask.kind { text = was } }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 26, style: .continuous) }

    /// Prism's own question stands at the bottom like its panels, where the thumb is.
    private var low: Bool { if case .files = ask.kind { room.kind == .narrow } else { false } }

    private var title: String {
        let host = ask.host
        return switch ask.kind {
        case .alert, .confirm, .prompt: t("{site} says", ["site": host])
        case .login: t("Sign in to {site}", ["site": host])
        case .media(let camera, let microphone):
            camera && microphone ? t("Let {site} use the camera and microphone?", ["site": host])
                : camera ? t("Let {site} use the camera?", ["site": host]) : t("Let {site} use the microphone?", ["site": host])
        case .app: t("Open in another app?")
        case .files(let all): all.isTorrent ? t("The page offers a torrent") : all.list.count == 1 ? t("Download this file?") : t("Download these {count} files?", ["count": all.list.count])
        }
    }

    private var detail: String? {
        switch ask.kind {
        case .alert(let m), .confirm(let m), .prompt(let m, _):
            // A page could write without end.
            return m.isEmpty ? nil : String(m.prefix(2000))
        case .login(let realm, let safe, let again):
            var lines: [String] = []
            if again { lines.append(t("The name or password isn't right.")) }
            if !realm.isEmpty { lines.append(t("The site says: {text}", ["text": String(realm.prefix(200))])) }
            if !safe { lines.append(t("The connection isn't encrypted; others could read the password.")) }
            return lines.isEmpty ? nil : lines.joined(separator: "\n")
        case .media: return t("It applies until you close Prism.")
        case .app(let url):
            return ask.host.isEmpty ? String(url.absoluteString.prefix(200))
                : t("{site} wants to open {target}", ["site": ask.host, "target": String(url.absoluteString.prefix(200))])
        case .files: return nil
        }
    }

    @ViewBuilder private var inputs: some View {
        switch ask.kind {
        case .prompt: Field(t("Answer"), text: $text, submit: .done) { answer(.text(text), silence) }
        case .login:
            Field(t("User name"), text: $text, plain: true, submit: .next)
            Field(t("Password"), text: $password, secret: true, submit: .go) { answer(.login(name: text, password: password), false) }
        default: EmptyView()
        }
    }

    @ViewBuilder private var buttons: some View {
        switch ask.kind {
        case .alert: one(t("OK (button)")) { answer(.yes, silence) }
        case .confirm: pair(t("Cancel"), t("OK (button)")) { answer(.yes, silence) }
        case .prompt: pair(t("Cancel"), t("OK (button)")) { answer(.text(text), silence) }
        case .login: pair(t("Cancel"), t("Sign in")) { answer(.login(name: text, password: password), false) }
        case .media: pair(t("Don't allow"), t("Allow")) { answer(.yes, false) }
        case .app: pair(t("Cancel"), t("Open")) { answer(.yes, silence) }
        case .files(let all):
            if all.isTorrent {
                pair(t("Cancel"), t("Choose files")) { answer(.take(.unsaid), false) }
            } else {
                switch store.mobileNeed(all.size) {
                case .nothing: pair(t("Cancel"), t("Download"), icon: "download") { answer(.take(.unsaid), false) }
                case let need:
                    MobileButtons(title: t("Download"), need: need, size: all.size) { answer(.take($0), false) }
                    ActionButton(t("Cancel"), kind: .ghost, wide: true) { answer(.no, false) }
                }
            }
        }
    }

    private func one(_ title: String, _ action: @escaping () -> Void) -> some View { ActionButton(title, wide: true) { action() } }

    /// Side by side, or under each other when the words are long or large.
    private func pair(_ no: String, _ yes: String, icon: String? = nil, _ action: @escaping () -> Void) -> some View {
        let a = ActionButton(no, kind: .secondary, wide: true) { answer(.no, silence) }
        let b = ActionButton(yes, icon: icon, wide: true) { action() }
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) { a; b }.frame(minWidth: 260)
            VStack(spacing: 8) { b; a }
        }
    }
}

/// The files a page gives: the name of each, how big it is and who has it.
private struct WishList: View {
    let all: FileWishes
    @Environment(\.theme) private var theme

    var body: some View {
        let shown = all.list.prefix(all.list.count > 4 ? 3 : 4)
        VStack(alignment: .leading, spacing: 12) {
            ForEach(Array(shown.enumerated()), id: \.element.key) { _, wish in
                HStack(spacing: 12) {
                    let look = FileKind.look(wish.name)
                    IconTile(look.icon, tint: theme.type(look.tint), side: 44)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(wish.name).type(.strong).lineLimit(2).truncationMode(.middle)
                        Text(Format.line(wish.size.map { Format.bytes($0) } ?? (wish.key.hasPrefix("magnet:") ? "BitTorrent" : t("Size unknown")), wish.host.isEmpty ? nil : wish.host))
                            .type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(1).truncationMode(.middle)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .accessibilityElement(children: .combine)
            }
            if all.list.count > shown.count {
                Text(t("and {count} more", ["count": all.list.count - shown.count])).type(.label).foregroundStyle(theme.text2)
            }
        }
    }
}
