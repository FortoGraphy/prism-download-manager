import Foundation
import Observation
import PrismCore
import PrismShared
import UIKit
import WebKit

/// SwiftUI has a `Tab` too.
typealias SavedTab = PrismCore.Tab

/// One tab. Its page (a web view) is made when the tab is first shown and can be put to sleep to
/// free memory; everything needed to bring it back stays here.
@Observable
final class BrowserTab: Identifiable {
    let id: String
    let isPrivate: Bool
    /// The page's address; "" while the tab has only shown the start page.
    var url: String
    var title: String
    var desktop: Bool
    var usedAt: Int64
    /// The picture in the grid of tabs.
    var preview: UIImage?

    /// The start page is shown. The page itself may wait behind it: "forward" leads back to it.
    var atStart: Bool
    var loading = false
    var progress = 0.0
    var canGoBack = false
    var canGoForward = false
    /// Everything on the page came over safe connections.
    var secure = false
    /// The page is light, so the glass over it is too, in both themes.
    var light = true
    /// The background it has said, and what stands where the page itself doesn't reach: white under a light
    /// page that has said none, as in every browser.
    var ground: RGBA?
    var paper: RGBA? { ground ?? (light ? RGBA(1, 1, 1) : nil) }
    /// The page has something to show; until then the canvas covers its white.
    var painted = false
    /// Nobody sees the page, so it is out of the window and stands still: no scripts drawing, no silent
    /// videos. It goes on where it was when it is shown again.
    var rests = false
    @ObservationIgnored var resting: Task<Void, Never>?
    var failure: PageFailure?
    var crashed = false
    /// What can be downloaded from the page.
    private(set) var finds: [PageFind] = []
    /// A video plays there and its address can't be read.
    private(set) var hiddenVideo = false
    /// The page was read on, or the words of the button were swiped away: only its icon stays, until the
    /// tab shows another page.
    var findsQuiet = false
    /// There was more than one thing on this page: the button leads to their list as long as it is here.
    private(set) var findsMany = false
    /// Waiting questions; the first is shown.
    private(set) var asks: [PageAsk] = []
    /// Windows the page wanted to open by itself.
    var blocked: [String] = []
    private(set) var page: WebPage?

    /// The tab it was opened from; "back" from its first page returns there.
    @ObservationIgnored var opener: String?
    /// The web view's own state: scrolling, back and forward.
    @ObservationIgnored var state: String?
    @ObservationIgnored var dialogs = DialogGuard()
    /// Whether the page may ask about a file.
    @ObservationIgnored var files = FileGuard()
    /// Its first page came from another part of Prism; "back" may lead there.
    @ObservationIgnored var brought = false
    /// What is under the finger.
    @ObservationIgnored var touched = TouchedElement()
    /// The last load sends a form: its answer can't be asked for again.
    @ObservationIgnored var posts = false
    /// The same for a frame in the page.
    @ObservationIgnored var framePosts = false
    /// The address was typed without "https", so plain http may be offered.
    @ObservationIgnored var typed = false
    @ObservationIgnored private var frames: [String: PageReport] = [:]
    @ObservationIgnored private var order: [String] = []
    @ObservationIgnored private var counting: Task<Void, Never>?
    @ObservationIgnored private var clearing: Task<Void, Never>?
    /// The finds belong to the page that is shown, not to the one before.
    @ObservationIgnored private var settled = false
    /// Since when the page says it has nothing any more.
    @ObservationIgnored private var bareSince: ContinuousClock.Instant?
    /// Players change what they play and lists throw their videos away: what is gone only for so long
    /// doesn't take the button with it.
    static let patience = Duration.milliseconds(2500)

    init(id: String = UUID().uuidString, url: String = "", title: String = "", desktop: Bool = false, isPrivate: Bool = false, usedAt: Int64 = .now) {
        self.id = id
        self.url = url
        self.title = title
        self.desktop = desktop
        self.isPrivate = isPrivate
        self.usedAt = usedAt
        atStart = url.isEmpty
    }

    convenience init(_ s: SavedTab) {
        self.init(id: s.id, url: s.url, title: s.title, desktop: s.desktop, usedAt: s.usedAt)
        state = s.state
    }

    var saved: SavedTab {
        SavedTab(id: id, url: url, title: title, icon: nil, desktop: desktop, state: state, usedAt: usedAt, private: isPrivate)
    }

    var host: String { Address.host(url) }

    /// Its name in lists.
    var name: String {
        if url.isEmpty { return t("Start page") }
        let title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        return title.isEmpty ? host : title
    }

    var back: Bool { !atStart && (canGoBack || !url.isEmpty) }
    var forward: Bool { atStart ? !url.isEmpty : canGoForward }

    // ----- the page

    func wake(_ page: WebPage) { self.page = page }

    /// Gives the memory of the page back. The tab stays as it is and loads again when shown.
    func sleep() {
        guard let page else { return }
        keepState()
        page.close()
        self.page = nil
        painted = false
        loading = false
        dropAsks()
    }

    func keepState() {
        if let s = page?.state { state = s }
    }

    // ----- questions

    func ask(_ ask: PageAsk) { asks.append(ask) }

    func answer(_ ask: PageAsk, _ answer: PageAsk.Answer) {
        asks.removeAll { $0.id == ask.id }
        ask.answer(answer)
    }

    func dropAsks() {
        let all = asks
        asks = []
        for a in all { a.answer(.gone) }
    }

    // ----- what is on the page

    /// Another document: nothing of the old one counts any more.
    func forgetFinds() {
        counting?.cancel()
        clearing?.cancel()
        clearing = nil
        frames = [:]
        order = []
        blocked = []
        anew()
        bare()
    }

    /// The same document shows another page, as YouTube does it. What the old one had goes away, unless the
    /// new one says in a moment what it has: the button doesn't blink then.
    func turned() {
        anew()
        clearing?.cancel()
        clearing = Task {
            try? await Task.sleep(for: .milliseconds(1300))
            guard !Task.isCancelled else { return }
            clearing = nil
            settled = true
            bare()
        }
    }

    /// For that moment the finds are still those of the page before.
    var isTurning: Bool { clearing != nil }

    private func anew() {
        settled = false
        bareSince = nil
        if findsQuiet { findsQuiet = false }
        if findsMany { findsMany = false }
    }

    private func bare() {
        if !finds.isEmpty { finds = [] }
        if hiddenVideo { hiddenVideo = false }
    }

    func gone(frame: String) {
        guard frames.removeValue(forKey: frame) != nil else { return }
        order.removeAll { $0 == frame }
    }

    /// A frame has said what it has. `count` asks the core which of it is worth offering, `site` whether
    /// the page is on a site with videos it knows.
    func heard(_ report: PageReport, site: @escaping (String) -> Bool = { _ in false }, count: @escaping (String, String, [PageLink]) async -> [PageFind]) {
        if frames[report.frame] == nil {
            // Ads open frames without an end.
            guard frames.count < 60 else { return }
            if report.top { order.insert(report.frame, at: 0) } else { order.append(report.frame) }
        }
        frames[report.frame] = report
        counting?.cancel()
        counting = Task {
            try? await Task.sleep(for: .milliseconds(120))
            if Task.isCancelled { return }
            let reports = order.compactMap { frames[$0] }
            let url = url
            let new = await count(url, title, reports.flatMap(\.links))
            // The page went elsewhere meanwhile.
            guard !Task.isCancelled, Address.page(url) == Address.page(self.url) else { return }
            let (all, hidden) = Self.worth(new, hidden: reports.contains(where: \.hidden), on: url, site: site(url))
            // The player of the new page may be on its way.
            if isTurning, FindsText(finds: all, hidden: hidden).count == 0 { return }
            if FindsText(finds: all, hidden: hidden).count == 0, settled, FindsText(finds: finds, hidden: hiddenVideo).count > 0 {
                let since = bareSince ?? .now
                bareSince = since
                try? await Task.sleep(until: since + Self.patience, clock: .continuous)
                guard !Task.isCancelled, Address.page(url) == Address.page(self.url) else { return }
            }
            clearing?.cancel()
            clearing = nil
            bareSince = nil
            settled = true
            if all != finds { finds = all }
            if hidden != hiddenVideo { hiddenVideo = hidden }
            let text = FindsText(finds: all, hidden: hidden)
            if text.count > 1, !text.isVideoPage, !findsMany { findsMany = true }
        }
    }

    /// In the lists of YouTube and the like the videos under the finger play by themselves. That is no
    /// video of the page.
    static func worth(_ finds: [PageFind], hidden: Bool, on url: String, site: Bool = false) -> (finds: [PageFind], hidden: Bool) {
        let page = finds.contains { $0.kind == .videoPage }
        if Address.isYouTube(url), !page { return (finds.filter { ![.stream, .video, .audio].contains($0.kind) }, false) }
        if site, !page { return (finds, false) }
        return (finds, hidden && !finds.contains { [.videoPage, .stream, .video].contains($0.kind) })
    }
}

extension Int64 {
    /// Milliseconds since 1970, as in the core.
    nonisolated static var now: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
}
