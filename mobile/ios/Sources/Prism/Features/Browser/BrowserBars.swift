import PrismCore
import PrismShared
import SwiftUI

/// The one row over a page, in every window the same: back, the address with loading again, how many
/// tabs there are, and the menu with everything else. One piece of glass; the app's own bar stays at
/// the bottom, so the way out of a page is always on the screen.
struct AddressBar: View {
    static let field: CGFloat = 52
    /// What the bar covers of the page.
    static func height(low: Bool) -> CGFloat { field + (low ? 8 : 14) }

    let browser: BrowserModel
    @Bindable var tab: BrowserTab
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.room) private var room

    var body: some View {
        HStack(spacing: 0) {
            IconButton("chevron-left", t("Back"), kind: .bare) { browser.back() }.accessibilityIdentifier("browser.back")
            address
            TabsButton(browser: browser)
            IconButton("more", t("Menu"), kind: .bare) { browser.sheet = .menu }.accessibilityIdentifier("browser.menu")
        }
        .padding(.horizontal, 4)
        .frame(height: Self.field)
        .surface(.card)
        .overlay(alignment: .bottom) {
            ZStack {
                if tab.loading { ProgressBeam(fraction: max(0.04, tab.progress), height: 3).padding(.horizontal, 26).transition(.opacity) }
            }
            .animation(.easeOut(duration: calm ? 0.1 : 0.25), value: tab.loading)
        }
        .overPage(.bar, in: Capsule())
        .frame(maxWidth: 860)
        .padding(.horizontal, room.kind == .narrow ? 12 : 16)
        .frame(maxWidth: .infinity)
        .padding(.top, room.low ? 2 : 6)
        // The page needs the room more; the whole address is in the panel behind the lock.
        .dynamicTypeSize(...DynamicTypeSize.accessibility1)
    }

    private var address: some View {
        HStack(spacing: 0) {
            Button { browser.sheet = .site } label: {
                Icon(sign.icon, size: 15, grows: false).foregroundStyle(sign.color).frame(width: 34, height: 44).contentShape(Rectangle())
            }
            .buttonStyle(PressStyle())
            .accessibilityLabel(sign.label)
            Button { withAnimation(Moves.quick(calm)) { browser.editing = true } } label: {
                Text(tab.host.isEmpty ? t("Search or type an address") : Address.shown(tab.url)).type(.body, most: 1.4, top: 22).lineLimit(1).truncationMode(tab.host.isEmpty ? .tail : .head)
                    .foregroundStyle(tab.host.isEmpty ? theme.text2 : theme.text)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(PressStyle(scale: 1))
            .accessibilityLabel(t("Address"))
            .accessibilityValue(tab.host)
            .accessibilityHint(t("Search or type an address"))
            .accessibilityIdentifier("browser.address")
            Button { if tab.loading { browser.stop() } else { browser.reload() } } label: {
                Icon(tab.loading ? "close" : "retry", size: 17, grows: false).foregroundStyle(theme.text2).frame(width: 38, height: 44).contentShape(Rectangle())
            }
            .buttonStyle(PressStyle())
            .accessibilityLabel(tab.loading ? t("Stop") : t("Load again"))
        }
        .frame(height: 40)
        .background(tab.isPrivate ? theme.selected : theme.well, in: Capsule())
    }

    private var sign: (icon: String, color: Color, label: String) {
        if tab.failure != nil { return ("warning", theme.warning, t("About the site")) }
        if tab.isPrivate { return ("eye-off", theme.text2, t("Private tab")) }
        if !Address.isSafe(tab.url) { return ("lock-open", theme.warning, t("The connection isn't secure")) }
        return ("lock-closed", theme.text3, t("Secure connection"))
    }
}

/// How many tabs there are; opens their grid.
struct TabsButton: View {
    let browser: BrowserModel
    /// By itself in a header, not in a bar.
    var framed = false
    @Environment(\.theme) private var theme

    var body: some View {
        let count = browser.inPrivate ? browser.privateTabs.count : browser.publicTabs.count
        Button { browser.openOverview() } label: {
            Text(verbatim: count > 99 ? "99+" : "\(count)")
                .font(.custom("Inter-SemiBold", fixedSize: count > 99 ? 9 : 12)).monospacedDigit()
                .foregroundStyle(theme.text)
                .frame(minWidth: 22, minHeight: 22)
                .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(theme.text, lineWidth: 2))
                .frame(width: 44, height: 44)
                .modifier(Framed(on: framed))
                .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle())
        .accessibilityLabel(t("Tabs"))
        .accessibilityValue("\(count)")
        .accessibilityIdentifier("browser.tabs")
    }
}

private struct Framed: ViewModifier {
    let on: Bool
    func body(content: Content) -> some View { if on { content.glassCircle(.control) } else { content } }
}

/// A short message about the page under its address, with one thing to do about it.
struct HintBar: View {
    let icon: String
    let text: String
    var button: (title: String, action: () -> Void)?
    let close: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 10) {
            Icon(icon, size: 18).foregroundStyle(theme.accent)
            Text(text).type(.caption, top: 21).lineLimit(4).frame(maxWidth: .infinity, alignment: .leading)
            if let button {
                Button(action: button.action) {
                    Text(button.title).type(.label, top: 23).fontWeight(.semibold).lineLimit(1).fixedSize().foregroundStyle(theme.accent).padding(.horizontal, 6).frame(minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
            }
            Button(action: close) {
                Icon("close", size: 16, grows: false).foregroundStyle(theme.text3).frame(width: 40, height: 44).contentShape(Rectangle())
            }
            .buttonStyle(PressStyle())
            .accessibilityLabel(t("Close"))
        }
        .padding(.leading, 16)
        .padding(.trailing, 6)
        .padding(.vertical, 4)
        .surface(.card)
        .overPage(.bar, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .frame(maxWidth: 560)
        .padding(.horizontal, 16)
    }
}

// ----- what was found on the page

/// The words for what is on a page.
struct FindsText {
    let finds: [PageFind]
    let hidden: Bool

    /// On the page of a video its stream is that same video once more.
    var videos: [PageFind] { finds.filter { $0.kind == .videoPage || $0.kind == .video || $0.kind == .stream && !isVideoPage } }
    var audio: [PageFind] { finds.filter { $0.kind == .audio } }
    var files: [PageFind] { finds.filter { $0.kind == .file } }
    var pictures: [PageFind] { finds.filter { $0.kind == .image } }
    /// Pictures are on every page, so they don't count.
    var count: Int { videos.count + audio.count + files.count + (hidden ? 1 : 0) }
    var isVideoPage: Bool { finds.contains { $0.kind == .videoPage } }

    var title: String {
        if let page = finds.first(where: { $0.kind == .videoPage }) { return Address.isPlaylist(page.url) ? t("Playlist") : t("This page is a video") }
        let v = videos.count + (hidden ? 1 : 0)
        if v == count { return t("{count} videos on this page", ["count": v]) }
        if audio.count == count { return t("{count} recordings on this page", ["count": count]) }
        if files.count == count { return t("{count} files on this page", ["count": count]) }
        return t("{count} videos and files on this page", ["count": count])
    }

    /// All of them together; nil when one of them doesn't say.
    static func size(_ picked: [PageFind]) -> UInt64? {
        picked.reduce(UInt64?(0)) { all, f in f.size.flatMap { s in all.map { $0 &+ s } } }
    }

    /// What the button does with the picked ones: "Download video", "Download 2 files · 68 MB".
    static func verb(_ picked: [PageFind], hidden: Bool = false) -> String {
        let count = picked.count + (hidden ? 1 : 0)
        let videos = picked.filter { [.videoPage, .stream, .video].contains($0.kind) }.count + (hidden ? 1 : 0)
        if count == 0 { return t("Pick what to download") }
        let size = hidden ? nil : size(picked)
        let kind: FindKind? = Set(picked.map(\.kind)).count == 1 && !hidden ? picked[0].kind : nil
        let word = switch true {
        case count == 1 && kind == .videoPage && Address.isPlaylist(picked[0].url): t("Download playlist")
        case count == 1 && videos == 1: t("Download video")
        case count == 1 && kind == .audio: t("Download the recording")
        case count == 1 && kind == .image: t("Download the picture")
        case count == 1: t("Download the file")
        case videos == count: t("Download {count} videos", ["count": count])
        case kind == .image: t("Download {count} pictures", ["count": count])
        default: t("Download {count} files", ["count": count])
        }
        return Format.line(word, size.flatMap { $0 > 0 ? Format.bytes($0) : nil })
    }

    /// The one thing the main button takes, when there is no doubt.
    var one: PageFind? {
        if let page = finds.first(where: { $0.kind == .videoPage }) { return page }
        let all = videos + audio + files
        return all.count == 1 && !hidden ? all.first : nil
    }
}

/// What the page has: "Download video", or "Download from the page 3". It has one place: its mark stands in
/// the corner over the bar and never moves, the words are before it. When the page is read on they fold away
/// once, and stay away until the tab shows another page. Only a tap on the words "Download video" downloads
/// something: when there is one thing and no doubt.
struct FindsBar: View {
    let browser: BrowserModel
    @Bindable var tab: BrowserTab
    @Environment(\.calm) private var calm
    @Environment(\.room) private var room
    @Environment(PrismStore.self) private var store
    @Environment(Notices.self) private var notices
    private let slip = Slip.shared

    var body: some View {
        let text = FindsText(finds: tab.finds, hidden: tab.hiddenVideo)
        // A message or the slip of a download has its place for a while (`OverBar`).
        let covered = notices.current != nil || slip.now != nil
        // Without the button what was found is still in the page's menu.
        let on = store.settings?.videoButton != false && !covered && text.count > 0
        // "Button on videos: Just the icon" in Settings.
        let short = tab.findsQuiet || store.settings?.videoButtonStyle == "compact"
        ZStack(alignment: .bottomTrailing) {
            if on {
                SwiftUI.Group {
                    if let one = tab.findsMany ? nil : text.one {
                        Staged(url: one.url) { FindsPill(face: .one(one, $0), text: text, short: short, browser: browser, tab: tab) }
                    } else {
                        FindsPill(face: .many(text.count), text: text, short: short, browser: browser, tab: tab)
                    }
                }
                .transition(.opacity)
            }
        }
        .frame(maxWidth: .infinity, alignment: .bottomTrailing)
        .padding(.horizontal, 16)
        .padding(.bottom, room.bar + 14)
        .animation(Moves.change(calm), value: on)
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }
}

private struct FindsPill: View {
    enum Face: Equatable {
        case one(PageFind, Slip.Stage)
        case many(Int)
    }

    let face: Face
    let text: FindsText
    let short: Bool
    let browser: BrowserModel
    let tab: BrowserTab
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions

    private static let side: CGFloat = 52

    var body: some View {
        Button { Task { await tap() } } label: {
            HStack(spacing: 0) {
                if !short {
                    Text(words).type(.button, digits: true, most: 1.4, top: 22).lineLimit(1).minimumScaleFactor(0.8)
                        .padding(.leading, 20)
                        .transition(.opacity)
                }
                mark.frame(width: Self.side, height: Self.side)
            }
            .foregroundStyle(theme.onSolid)
            .background(theme.solid)
            .clipShape(Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(StillStyle())
        .overlay(alignment: .topTrailing) { if short, text.count > 1 { count } }
        .shadow(color: theme.solid.opacity(theme.lightweight ? 0 : 0.35), radius: 14, y: 6)
        .animation(Moves.change(calm), value: short)
        .animation(Moves.quick(calm), value: said)
        .accessibilityLabel(short ? t("Download from the page") + ". " + text.title : words)
        .accessibilityIdentifier(takes ? "browser.get" : "browser.finds")
        .simultaneousGesture(DragGesture(minimumDistance: 16).onEnded { if $0.translation.height > 20 { tab.findsQuiet = true } })
    }

    /// Its words name one thing, so a tap does it; else it leads to the list.
    private var takes: Bool { if case .one = face, !short { true } else { false } }

    private var stage: Slip.Stage { if case .one(_, let s) = face { s } else { .none } }

    /// Changes with what is said, not with each per cent.
    private var said: Int {
        switch stage {
        case .none: 0
        case .asking: 1
        case .runs(_, let part, _): part == nil ? 2 : 3
        case .waits: 4
        case .paused: 5
        case .failed: 6
        case .done: 7
        }
    }

    private var words: String {
        guard case .one(let find, let stage) = face else { return Format.line(t("Download from the page"), "\(text.count)") }
        return switch stage {
        case .none: FindsText.verb([find])
        case .asking: t("Finding out…")
        case .runs: stage.said ?? t("Starting…")
        case .waits(_, let why): why
        case .paused: t("Resume")
        case .failed: t("Try again")
        case .done: t("Open")
        }
    }

    @ViewBuilder private var mark: some View {
        switch stage {
        case .asking: ring(nil)
        case .runs(_, let part, _): ring(part)
        case .waits: Icon("status-paused", size: 20, grows: false)
        case .failed: Icon("retry", size: 20, grows: false)
        case .done(let id): Icon(store.item(id)?.openIcon ?? "open-file", size: 20, grows: false)
        case .none, .paused: Icon("download", size: 20, grows: false)
        }
    }

    private func ring(_ part: Double?) -> some View { ProgressRing(fraction: part, width: 2.5, ink: theme.onSolid).frame(width: 22, height: 22) }

    private var count: some View {
        Text(verbatim: text.count > 99 ? "99+" : "\(text.count)").font(.custom("Inter-Bold", fixedSize: 11)).monospacedDigit().foregroundStyle(theme.solid)
            .padding(.horizontal, 5).frame(minWidth: 20, minHeight: 20)
            .background(theme.onSolid, in: Capsule())
            .offset(x: 3, y: -3)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    private func tap() async {
        guard takes else { return browser.sheet = .finds }
        // The next video has just come and the button is still about the last one: a moment, then it's right.
        while tab.isTurning { try? await Task.sleep(for: .milliseconds(50)) }
        let text = FindsText(finds: tab.finds, hidden: tab.hiddenVideo)
        guard let find = tab.findsMany ? nil : text.one else {
            if text.count > 0 { browser.sheet = .finds }
            return
        }
        switch Slip.shared.stage(of: find.url, in: store) {
        case .none:
            // On mobile data its list says so before anything starts.
            if store.mobileNeed(find.size) == .nothing { await browser.download([find], from: tab) } else { browser.sheet = .finds }
        case .asking: break
        case .runs(let id, _, _), .waits(let id, _):
            nav.leave()
            nav.show(item: id)
        case .paused(let id), .failed(let id): if let i = store.item(id) { await actions.main(i) }
        case .done(let id): if let i = store.item(id) { actions.opening(i) }
        }
    }
}
