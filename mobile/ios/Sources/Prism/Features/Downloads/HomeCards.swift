import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// Whether something worth downloading was copied. Only the kind of the content is looked at
/// (`detectPatterns`), so iOS doesn't tell the user that Prism reads the clipboard; it is read
/// after they press Paste.
@Observable
final class Clipboard {
    static let shared = Clipboard()

    /// A link is there that wasn't offered yet.
    private(set) var offer = false
    @ObservationIgnored private var hiding: Task<Void, Never>?
    private static let key = "clipboard.seen"

    /// When Prism comes to the front.
    func look(_ settings: AppSettings?) {
        guard settings?.clipboardWatch == true else { return offer = false }
        let board = UIPasteboard.general
        let now = board.changeCount
        guard now != UserDefaults.standard.integer(forKey: Self.key) else { return }
        Task {
            guard await Self.hasLink(board), board.changeCount == now else { return }
            // The same thing is offered once.
            UserDefaults.standard.set(now, forKey: Self.key)
            offer = true
            hiding?.cancel()
            hiding = Task {
                try? await Task.sleep(for: .seconds(UIAccessibility.isVoiceOverRunning ? 60 : 20))
                if !Task.isCancelled { offer = false }
            }
        }
    }

    func close() {
        hiding?.cancel()
        offer = false
    }

    /// What Prism has copied itself.
    func ours() {
        UserDefaults.standard.set(UIPasteboard.general.changeCount, forKey: Self.key)
        close()
    }

    private static func hasLink(_ board: UIPasteboard) async -> Bool {
        if board.hasURLs { return true }
        guard board.hasStrings else { return false }
        return await withCheckedContinuation { next in
            board.detectPatterns(for: [.probableWebURL]) { found in
                next.resume(returning: (try? found.get())?.contains(.probableWebURL) ?? false)
            }
        }
    }

#if DEBUG || PRISM_GALLERY
    func show() { offer = true }
#endif
}

/// "There is a link in the clipboard", at the top of the list for a while.
struct ClipboardCard: View {
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) { mark; words; paste; close }
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 12) { mark; words; close }
                paste
            }
        }
        .padding(.leading, 16)
        .padding(.trailing, 6)
        .padding(.vertical, 10)
        .background(theme.selected, in: shape)
        .overlay(shape.strokeBorder(theme.accent.opacity(0.35), lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("clipboard")
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 20, style: .continuous) }
    private var mark: some View { Icon("link", size: 22).foregroundStyle(theme.accent) }

    private var words: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(t("Copied link")).type(.strong)
            Text(t("Download it?")).type(.caption).foregroundStyle(theme.text2)
        }
        .frame(minWidth: 90, maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private var paste: some View {
        PasteButton(payloadType: String.self) { texts in
            Task { @MainActor in
                Clipboard.shared.close()
                await actions.add(texts.joined(separator: "\n"))
            }
        }
        .buttonBorderShape(.capsule)
        .tint(theme.solid)
    }

    private var close: some View { IconButton("close", t("Close"), kind: .bare) { Clipboard.shared.close() } }
}

/// What the core says about the list itself: it was damaged and Prism repaired it.
struct ListNoticeCard: View {
    let notice: PrismCore.Notice
    @Environment(PrismStore.self) private var store
    @Environment(Home.self) private var home
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Icon("warning", size: 22).foregroundStyle(theme.warning).padding(.top, 11)
            Text(t(notice.text)).type(.body).frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 11)
            IconButton("close", t("Close"), kind: .bare) { home.close(noticeOf: store) }
        }
        .padding(.leading, 16)
        .padding(.trailing, 4)
        .background(theme.warning.opacity(0.1), in: shape)
        .overlay(shape.strokeBorder(theme.warning.opacity(0.35), lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("list.notice")
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 20, style: .continuous) }
}

/// The system stopped a download, and there is a setting against that: see `KeepOffer`.
struct KeepCard: View {
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Icon("battery", size: 22).foregroundStyle(theme.accent).padding(.top, 10)
            VStack(alignment: .leading, spacing: 4) {
                Text(Background.paused).type(.strong)
                Text(t("Prism can keep going with the screen off. It plays silence for that and uses more battery.")).type(.body).foregroundStyle(theme.text2)
                ActionButton(t("Turn on"), kind: .secondary, small: true) {
                    guard await actions.attempt({ try await actions.store.set(KeepOffer.path, .flag(true)) }) else { return }
                    KeepOffer.shared.close()
                    actions.notices.say(t("Keep going with the screen off") + ": " + t("On"))
                }
                .padding(.top, 6)
                .accessibilityIdentifier("keep.on")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 10)
            IconButton("close", t("Close"), kind: .bare) { KeepOffer.shared.close() }
        }
        .padding(.leading, 16)
        .padding(.trailing, 4)
        .background(theme.raised.opacity(0.86), in: shape)
        .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("keep.card")
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 20, style: .continuous) }
}

/// News from Prism's authors.
struct AnnouncementCard: View {
    let news: Announcement
    @Environment(PrismStore.self) private var store
    @Environment(\.openURL) private var openURL
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Icon("bell", size: 22).foregroundStyle(theme.accent).padding(.top, 10)
            AnnouncementText(news: news).padding(.vertical, 10)
            IconButton("close", t("Close"), kind: .bare) { store.seen(news) }
        }
        .padding(.leading, 16)
        .padding(.trailing, 4)
        .background(theme.raised.opacity(0.86), in: shape)
        .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("announcement")
    }

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 20, style: .continuous) }
}

private struct AnnouncementText: View {
    let news: Announcement
    @Environment(PrismStore.self) private var store
    @Environment(\.openURL) private var openURL
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(news.title).type(.strong)
            Text(news.body).type(.body).foregroundStyle(theme.text2)
            if let url = news.url.flatMap(URL.init), url.scheme == "https" {
                ActionButton(news.button ?? t("Open"), kind: .secondary, small: true) {
                    openURL(url)
                    store.seen(news)
                }
                .padding(.top, 6)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension PrismStore {
    /// It was read: it doesn't come again.
    func seen(_ news: Announcement) {
        announcement = nil
        guard let core else { return }
        Task.detached(priority: .utility) { core.announcementSeen(id: news.id) }
    }
}
