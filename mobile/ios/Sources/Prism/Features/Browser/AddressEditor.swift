import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// Writing an address or something to search for, with suggestions under it. It covers the page
/// until something is chosen.
struct AddressEditor: View {
    let browser: BrowserModel
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @State private var text = ""
    @State private var list: [Suggestion] = []
    /// The address as it was: it isn't searched for until it is changed.
    @State private var first = ""

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                HStack(spacing: 10) {
                    Icon(browser.inPrivate ? "eye-off" : "search", size: 19, grows: false).foregroundStyle(theme.text3)
                    AddressInput(text: $text, prompt: t("Search or type an address"), color: theme.palette.text, faint: theme.palette.text3, accent: theme.accents.text, go: { go(text) }, cancel: close)
                        .frame(maxWidth: .infinity).fixedSize(horizontal: false, vertical: true)
                    if !text.isEmpty {
                        Button { text = "" } label: {
                            Icon("x-circle", size: 19, grows: false).foregroundStyle(theme.text3).frame(width: 44, height: 44).contentShape(Rectangle())
                        }
                        .buttonStyle(PressStyle())
                        .accessibilityLabel(t("Clear"))
                    }
                }
                .padding(.leading, 18)
                .frame(minHeight: AddressBar.field)
                .glassCapsule(.bar)
                .overlay(Capsule().strokeBorder(theme.accent, lineWidth: 1.5))
                Button(action: close) {
                    Text(t("Cancel")).type(.label, most: 1.3).fontWeight(.semibold).foregroundStyle(theme.accent)
                        .padding(.horizontal, 8).frame(minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 6)
            .frame(maxWidth: 760)
            .frame(maxWidth: .infinity)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let tab = browser.current, !tab.url.isEmpty, text == first { here(tab) }
                    ForEach(Array(list.enumerated()), id: \.offset) { _, s in row(s) }
                    // Before anything is written: where the user has just been.
                    if list.isEmpty, text.isEmpty || text == first, !browser.inPrivate {
                        // Nothing visited yet: not an empty screen.
                        if browser.recent.isEmpty, browser.current?.url.isEmpty != false {
                            VStack(alignment: .leading, spacing: 14) {
                                Text(t("Type an address, or what you're looking for.")).type(.label).foregroundStyle(theme.text2)
                                Button { close(); browser.openTube() } label: { TubeCard() }.buttonStyle(PressStyle(scale: 0.99))
                            }
                            .padding(.top, 10)
                        }
                        ForEach(browser.recent, id: \.id) { v in row(Suggestion(kind: .history, title: v.title.isEmpty ? v.host : v.title, url: v.url)) }
                    }
                }
                .padding(.horizontal, room.margin)
                .padding(.top, 6)
                .padding(.bottom, 24)
                .frame(maxWidth: 760)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(Backdrop().underBars())
        .overlay(alignment: .leading) { EdgeSwipe(back: close) }
        .onAppear {
            first = browser.current.map { $0.atStart ? "" : $0.url } ?? ""
            text = first
        }
        .task(id: text) {
            let input = text == first ? "" : text
            // At once what can be opened, with the earlier suggestions that still fit; the words of
            // the search engine may take seconds.
            let now = await browser.suggest(input, online: false)
            guard !Task.isCancelled else { return }
            list = Suggestions.join(now, list, for: input)
            // Fast typing waits for its end.
            try? await Task.sleep(for: .milliseconds(90))
            guard !Task.isCancelled, !input.isEmpty else { return }
            let new = await browser.suggest(input)
            if !Task.isCancelled { list = new }
        }
        .accessibilityAction(.escape, close)
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
    }

    private func close() { browser.editing = false }

    private func go(_ what: String) { Task { await browser.go(what) } }

    /// The page itself: its address is what people come here for most often.
    private func here(_ tab: BrowserTab) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                SiteTile(url: tab.url, title: tab.title, side: 40)
                VStack(alignment: .leading, spacing: 2) {
                    Text(tab.name).type(.strong).lineLimit(1)
                    Text(tab.url).type(.caption).foregroundStyle(theme.text2).lineLimit(2).truncationMode(.middle)
                }
                .padding(.leading, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
                IconButton("copy", t("Copy address"), kind: .accent) { browser.copy(tab.url) }
                IconButton("share-up", t("Share"), kind: .accent) { browser.share(tab.url) }
            }
            .padding(.vertical, 8)
            Hairline()
        }
    }

    private func row(_ s: Suggestion) -> some View {
        let search = s.kind == .search
        return HStack(spacing: 0) {
            Button { if search { go(s.title) } else { go(s.url) } } label: {
                HStack(spacing: 14) {
                    Icon(icon(s.kind), size: 20, grows: false).foregroundStyle(s.kind == .bookmark ? theme.accent : theme.text3).frame(width: 24)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(s.title.isEmpty ? Address.host(s.url) : s.title).type(.body).lineLimit(1)
                        if !search { Text(Address.host(s.url)).type(.caption).foregroundStyle(theme.text2).lineLimit(1) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(minHeight: 54)
                .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 0.99))
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(search ? t("Search for “{text}”", ["text": s.title]) : "\(s.title), \(Address.host(s.url))")
            .accessibilityAddTraits(.isButton)
            if search {
                Button { text = s.title + " " } label: {
                    Icon("arrow-left", size: 18, grows: false).rotationEffect(.degrees(45)).foregroundStyle(theme.text3).frame(width: 44, height: 54).contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
                .accessibilityLabel(t("Write “{text}” into the bar", ["text": s.title]))
            }
        }
    }

    private func icon(_ kind: SuggestionKind) -> String {
        switch kind {
        case .bookmark: "star"
        case .history: "history"
        case .search: "search"
        case .address: "globe"
        }
    }
}

nonisolated enum Suggestions {
    /// What is known at once and those of the earlier ones that still belong to `input`.
    static func join(_ now: [Suggestion], _ earlier: [Suggestion], for input: String) -> [Suggestion] {
        let input = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !input.isEmpty else { return now }
        let known = Set(now.map(\.url))
        return now + earlier.filter { s in
            !known.contains(s.url) && s.kind != .address
                && (s.title.localizedCaseInsensitiveContains(input) || s.kind != .search && s.url.localizedCaseInsensitiveContains(input))
                // The search for the letters written before.
                && !(s.kind == .search && input.lowercased().hasPrefix(s.title.lowercased()))
        }
    }
}

/// The system's text field: it selects the whole address when it opens and has the keyboard for
/// addresses and words at once.
struct AddressInput: UIViewRepresentable {
    @Binding var text: String
    let prompt: String
    let color, faint, accent: RGBA
    let go: () -> Void
    let cancel: () -> Void

    func makeCoordinator() -> Hand { Hand(self) }

    func makeUIView(context: Context) -> UITextField {
        let f = AddressTextField()
        f.keyboardType = .webSearch
        f.returnKeyType = .go
        f.autocorrectionType = .no
        f.autocapitalizationType = .none
        f.spellCheckingType = .no
        f.smartQuotesType = .no
        f.smartDashesType = .no
        f.enablesReturnKeyAutomatically = true
        f.adjustsFontForContentSizeCategory = true
        f.font = UIFontMetrics(forTextStyle: .body).scaledFont(for: UIFont(name: "Inter-Regular", size: 16) ?? .systemFont(ofSize: 16), maximumPointSize: 28)
        f.delegate = context.coordinator
        f.addTarget(context.coordinator, action: #selector(Hand.typed(_:)), for: .editingChanged)
        f.accessibilityIdentifier = "browser.address"
        f.setContentHuggingPriority(.defaultLow, for: .horizontal)
        f.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return f
    }

    func updateUIView(_ f: UITextField, context: Context) {
        context.coordinator.view = self
        if f.text != text { f.text = text }
        f.textColor = Self.color(color)
        f.tintColor = Self.color(accent)
        f.accessibilityLabel = prompt
        f.attributedPlaceholder = NSAttributedString(string: prompt, attributes: [.foregroundColor: Self.color(faint)])
    }

    /// As wide as there is room, one line high.
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UITextField, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 200, height: max(46, uiView.intrinsicContentSize.height + 12))
    }

    private static func color(_ c: RGBA) -> UIColor { UIColor(red: c.r, green: c.g, blue: c.b, alpha: c.a) }

    final class Hand: NSObject, UITextFieldDelegate {
        var view: AddressInput
        init(_ view: AddressInput) { self.view = view }

        @objc func typed(_ f: UITextField) { view.text = f.text ?? "" }

        func textFieldShouldReturn(_ f: UITextField) -> Bool {
            view.text = f.text ?? ""
            f.resignFirstResponder()
            view.go()
            return false
        }
    }
}

/// Takes the keyboard as soon as it is on the screen, with the whole address selected.
final class AddressTextField: UITextField {
    private var taken = false

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil, !taken else { return }
        taken = true
        DispatchQueue.main.async { [weak self] in
            guard let self, window != nil else { return }
            becomeFirstResponder()
            selectAll(nil)
        }
    }
}

/// The sign of a site: the first letter of its name in its colour. Icons of sites aren't loaded:
/// that would tell them, or somebody else, which pages are in the lists.
struct SiteTile: View {
    let url: String
    var title = ""
    var side: CGFloat = 44
    @Environment(\.theme) private var theme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: side * 0.31, style: .continuous)
        Text(verbatim: Address.letter(url))
            .font(.custom("InterDisplay-Bold", fixedSize: side * 0.4))
            .foregroundStyle(RGBA(hex: "#0c0e14")!.color)
            .frame(width: side, height: side)
            .background(Theme(dark: true).ray(Address.colour(url)), in: shape)
            .accessibilityHidden(true)
    }
}
