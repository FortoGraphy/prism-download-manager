import Foundation
import PrismCore
import PrismShared
import UIKit
import WebKit

#if ISIM
typealias ActionAnswer = (WKNavigationActionPolicy, WKWebpagePreferences) -> Void
typealias ResponseAnswer = (WKNavigationResponsePolicy) -> Void
typealias ChallengeAnswer = (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
typealias AlertAnswer = () -> Void
typealias ConfirmAnswer = (Bool) -> Void
typealias PromptAnswer = (String?) -> Void
typealias MediaAnswer = (WKPermissionDecision) -> Void
typealias MenuAnswer = (UIContextMenuConfiguration?) -> Void
#else
typealias ActionAnswer = @MainActor @Sendable (WKNavigationActionPolicy, WKWebpagePreferences) -> Void
typealias ResponseAnswer = @MainActor @Sendable (WKNavigationResponsePolicy) -> Void
typealias ChallengeAnswer = @MainActor @Sendable (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
typealias AlertAnswer = @MainActor @Sendable () -> Void
typealias ConfirmAnswer = @MainActor @Sendable (Bool) -> Void
typealias PromptAnswer = @MainActor @Sendable (String?) -> Void
typealias MediaAnswer = @MainActor @Sendable (WKPermissionDecision) -> Void
typealias MenuAnswer = @MainActor @Sendable (UIContextMenuConfiguration?) -> Void
#endif

final class PrismWebView: WKWebView {
    fileprivate(set) weak var page: WebPage?
    /// The last touch: windows opened without one are the page's own idea.
    private(set) var touchedAt = Date.distantPast

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        if event != nil { touchedAt = Date() }
        return super.hitTest(point, with: event)
    }

    func pressed() { touchedAt = Date() }

    /// The last tap on a link or a button of the page.
    private(set) var pickedAt = Date.distantPast

    func picked() { pickedAt = Date() }

    /// One touch opens one window.
    func useTouch() { touchedAt = .distantPast }
}

/// The live page of a tab: the web view, and everything it tells and asks.
final class WebPage: NSObject {
    let view: PrismWebView
    private(set) weak var tab: BrowserTab?
    private unowned let browser: BrowserModel
    private var watching: [NSKeyValueObservation] = []
    private var lastOffset: CGFloat = 0
    private var travelled: CGFloat = 0
    /// What loads now, for the error page: a failed load takes its address with it.
    private var wanted = ""
    /// The page that came is an error of the site; with which code.
    private var refused: Int?
    private var visit: Task<Void, Never>?
    /// When this page came. A title that comes a little later than it still belongs into the history.
    private var came = ContinuousClock.now

    init(tab: BrowserTab, browser: BrowserModel, configuration: WKWebViewConfiguration) {
        self.tab = tab
        self.browser = browser
        view = PrismWebView(frame: CGRect(x: 0, y: 0, width: 390, height: 700), configuration: configuration)
        super.init()
        view.page = self
        view.navigationDelegate = self
        view.uiDelegate = self
        view.allowsBackForwardNavigationGestures = true
        view.allowsLinkPreview = true
        view.isFindInteractionEnabled = true
        #if DEBUG
        view.isInspectable = true
        #endif
        look()
        let pull = UIRefreshControl()
        pull.addTarget(self, action: #selector(pulled(_:)), for: .valueChanged)
        view.scrollView.refreshControl = pull
        watch()
    }

    /// How pages are shown: the size of the text and the dark look.
    func look() {
        if view.pageZoom != browser.zoom { view.pageZoom = browser.zoom }
        let style: UIUserInterfaceStyle = browser.darkPages ? .unspecified : .light
        if view.overrideUserInterfaceStyle != style { view.overrideUserInterfaceStyle = style }
    }

    private func watch() {
        watching = [
            view.observe(\.title) { [weak self] v, _ in MainActor.assumeIsolated { self?.titled(v.title) } },
            view.observe(\.url) { [weak self] v, _ in MainActor.assumeIsolated { self?.moved(v.url) } },
            view.observe(\.isLoading) { [weak self] v, _ in MainActor.assumeIsolated { self?.tab?.loading = v.isLoading } },
            view.observe(\.estimatedProgress) { [weak self] v, _ in MainActor.assumeIsolated { self?.tab?.progress = v.estimatedProgress } },
            view.observe(\.canGoBack) { [weak self] v, _ in MainActor.assumeIsolated { self?.tab?.canGoBack = v.canGoBack } },
            view.observe(\.canGoForward) { [weak self] v, _ in MainActor.assumeIsolated { self?.tab?.canGoForward = v.canGoForward } },
            view.observe(\.hasOnlySecureContent) { [weak self] v, _ in MainActor.assumeIsolated { self?.tab?.secure = v.hasOnlySecureContent } },
            view.observe(\.underPageBackgroundColor) { [weak self] v, _ in MainActor.assumeIsolated { self?.coloured(v.underPageBackgroundColor) } },
            view.scrollView.observe(\.contentOffset) { [weak self] v, _ in MainActor.assumeIsolated { self?.scrolled(v) } },
        ]
    }

    /// Lets everything go; nothing of it calls back afterwards.
    func close() {
        visit?.cancel()
        for w in watching { w.invalidate() }
        watching = []
        view.navigationDelegate = nil
        view.uiDelegate = nil
        view.stopLoading()
        view.removeFromSuperview()
        tab = nil
    }

    // ----- loading

    func load(_ url: String) {
        // The web view does nothing with an address it can't read, not even fail.
        guard let u = URL(string: url) else {
            tab?.failure = PageFailure(NSError(domain: NSURLErrorDomain, code: NSURLErrorBadURL), url: url)
            return
        }
        wanted = url
        tab?.failure = nil
        tab?.crashed = false
        // From the tap on. The web view says it itself only when its own process runs, and the first page
        // after the start stood empty until then.
        tab?.loading = true
        tab?.progress = 0
        view.load(URLRequest(url: u))
    }

    /// Back as it was, or at least at the same address.
    func restore(_ state: String?, url: String) {
        #if !ISIM
        if let state, let data = Data(base64Encoded: state) {
            wanted = url
            view.interactionState = data
            if view.url != nil || view.isLoading { return }
        }
        #endif
        load(url)
    }

    /// Something so big isn't worth writing to the disk after every page.
    var state: String? {
        #if ISIM
        return nil
        #else
        guard let data = view.interactionState as? Data, data.count < 512 * 1024 else { return nil }
        return data.base64EncodedString()
        #endif
    }

    func again() {
        guard let tab else { return }
        if tab.failure != nil || tab.crashed || view.url == nil {
            load(tab.failure?.url ?? tab.url)
        } else {
            view.reload()
        }
    }

    @objc private func pulled(_ c: UIRefreshControl) {
        again()
        // The beam under the address shows the rest.
        Task {
            try? await Task.sleep(for: .milliseconds(600))
            c.endRefreshing()
        }
    }

    // ----- what the web view says

    private func titled(_ title: String?) {
        guard let tab, let title, title != tab.title else { return }
        tab.title = String(title.prefix(500))
        browser.changed()
        if !view.isLoading, ContinuousClock.now - came < .seconds(15) { visited(after: 700) }
    }

    /// The address has changed: a new page, or the same page showing something else.
    private func moved(_ url: URL?) {
        guard let tab, let url, url.absoluteString != "about:blank" || tab.url.isEmpty else { return }
        let new = url.absoluteString
        guard new != tab.url else { return }
        // A page that is loading says itself when the old one is gone.
        if Address.page(new) != Address.page(tab.url), !view.isLoading { tab.turned() }
        tab.url = new
        came = .now
        browser.changed()
        // Without loading: the script notices it too and sends what is there now.
        if !view.isLoading { visited(after: 1500) }
    }

    private func visited(after ms: Int) {
        visit?.cancel()
        visit = Task {
            try? await Task.sleep(for: .milliseconds(ms))
            guard !Task.isCancelled, let tab, tab.failure == nil else { return }
            await browser.visited(tab)
        }
    }

    /// The page's own background.
    private func coloured(_ color: UIColor?) {
        var (r, g, b, a) = (CGFloat(1), CGFloat(1), CGFloat(1), CGFloat(1))
        guard let tab, let color, color.resolvedColor(with: view.traitCollection).getRed(&r, green: &g, blue: &b, alpha: &a) else { return }
        let light = 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.45
        if light != tab.light { tab.light = light }
        let ground = a < 0.99 ? nil : RGBA(Double(r), Double(g), Double(b))
        if ground != tab.ground { tab.ground = ground }
    }

    /// Down for a while: the page is being read, and the button on it keeps only its icon.
    private func scrolled(_ s: UIScrollView) {
        guard let tab else { return }
        // The bars change the insets, so a step is measured without them.
        let y = s.contentOffset.y + s.adjustedContentInset.top
        let step = s.contentOffset.y - lastOffset
        lastOffset = s.contentOffset.y
        guard s.isTracking || s.isDragging || s.isDecelerating else { return }
        let room = s.contentSize.height - s.bounds.height
        guard y > 8, room >= 200 else { return travelled = 0 }
        travelled = step * travelled < 0 ? step : travelled + step
        if travelled > 60, !tab.findsQuiet { tab.findsQuiet = true }
    }

    /// A small picture of what is visible now.
    func picture() async -> UIImage? {
        guard let tab, tab.painted, tab.failure == nil, !tab.crashed, view.bounds.width > 1, view.window != nil else { return nil }
        let c = WKSnapshotConfiguration()
        #if !ISIM
        // Without what is under the bars.
        c.rect = view.bounds.inset(by: view.safeAreaInsets)
        #endif
        c.snapshotWidth = 360
        c.afterScreenUpdates = false
        let image: UIImage? = await withCheckedContinuation { done in view.takeSnapshot(with: c) { image, _ in done.resume(returning: image) } }
        guard let image, image.size.width > 1 else { return nil }
        // A page without a background of its own is see-through in the picture; browsers show white.
        let format = UIGraphicsImageRendererFormat()
        format.opaque = true
        format.scale = image.scale
        return UIGraphicsImageRenderer(size: image.size, format: format).image { c in
            UIColor.white.setFill()
            c.fill(CGRect(origin: .zero, size: image.size))
            image.draw(at: .zero)
        }
    }

    var userAgent: String? {
        get async { try? await view.evaluateJavaScript("navigator.userAgent") as? String }
    }

    /// Something plays in the page that can be heard. A silent video doesn't count, nor what is paused.
    /// What plays in a frame of another site can't be asked, so it counts.
    func isHeard() async -> Bool {
        #if ISIM
        return false
        #else
        guard await view.requestMediaPlaybackState() == .playing else { return false }
        let ask = "[...document.querySelectorAll('video,audio')].filter(m => !m.paused).map(m => m.muted || m.volume == 0 ? 0 : 1).join('')"
        guard let said = try? await view.evaluateJavaScript(ask) as? String, !said.isEmpty else { return true }
        return said.contains("1")
        #endif
    }

    func find() { view.findInteraction?.presentFindNavigator(showingReplace: false) }
}

// ----- moving from page to page

extension WebPage: WKNavigationDelegate {
    /// Opens the page here and never in another app: that would happen without a question.
    /// (3 = "allow without trying an app link"; Apple has no name for it in Swift.)
    private static let here = WKNavigationActionPolicy(rawValue: 3) ?? .allow

    @objc(webView:decidePolicyForNavigationAction:preferences:decisionHandler:)
    func webView(
        _ webView: WKWebView, decidePolicyFor action: WKNavigationAction, preferences: WKWebpagePreferences,
        decisionHandler: @escaping ActionAnswer
    ) {
        preferences.preferredContentMode = tab?.desktop == true ? .desktop : .recommended
        let policy = decide(action)
        decisionHandler(policy, preferences)
        if policy == .cancel, action.targetFrame?.isMainFrame ?? true, let tab { browser.settle(tab) }
    }

    private func decide(_ action: WKNavigationAction) -> WKNavigationActionPolicy {
        guard let tab, let url = action.request.url else { return .cancel }
        let main = action.targetFrame?.isMainFrame ?? true
        switch url.scheme?.lowercased() ?? "" {
        case "http", "https": break
        case "about", "blob", "data", "javascript", "srcdoc":
            // What becomes a download is asked about before anything of it is kept (`PageKeeper`).
            return action.shouldPerformDownload ? .download : .allow
        case "magnet":
            if assisted(action) { view.picked() }
            browser.offer(torrent: url.absoluteString, picked: justPicked, tab: tab)
            return .cancel
        case "file", "filesystem": return .cancel
        default:
            browser.askApp(url, tapped: action.navigationType == .linkActivated && justPicked, tab: tab)
            return .cancel
        }
        let posts = action.request.httpMethod?.uppercased() == "POST"
        if main { tab.posts = posts } else { tab.framePosts = posts }
        if assisted(action) { view.picked() }
        // The server's answer says its name and size, and then the user is asked.
        if action.shouldPerformDownload { return .download }
        guard main else { return Self.here }
        if action.navigationType != .backForward, action.navigationType != .reload, browser.wantsTube(url.absoluteString, tab: tab) { return .cancel }
        if action.navigationType == .linkActivated {
            tab.typed = false
            // VoiceOver opens links without a touch.
            if assisted(action) { view.pressed() }
        }
        wanted = url.absoluteString
        return Self.here
    }

    private func assisted(_ action: WKNavigationAction) -> Bool {
        action.navigationType == .linkActivated && (UIAccessibility.isVoiceOverRunning || UIAccessibility.isSwitchControlRunning)
    }

    /// The user has just tapped a link or a button here: what comes now is an answer to it.
    /// A link or a button on it was tapped a moment ago.
    var justPicked: Bool { Date().timeIntervalSince(view.pickedAt) < 12 }

    @objc(webView:decidePolicyForNavigationResponse:decisionHandler:)
    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse, decisionHandler: @escaping ResponseAnswer) {
        decisionHandler(decide(response))
    }

    private func decide(_ r: WKNavigationResponse) -> WKNavigationResponsePolicy {
        guard let tab, let url = r.response.url else { return .allow }
        let http = r.response as? HTTPURLResponse
        if r.isForMainFrame { refused = http.flatMap { $0.statusCode >= 400 ? $0.statusCode : nil } }
        if let code = http?.statusCode, code >= 400 { return .allow }
        let attached = (http?.value(forHTTPHeaderField: "Content-Disposition") ?? "").lowercased().hasPrefix("attachment")
        let web = Address.isWeb(url)
        let posts = r.isForMainFrame ? tab.posts : tab.framePosts
        let mime = r.response.mimeType
        let size = r.response.expectedContentLength > 0 ? UInt64(r.response.expectedContentLength) : nil
        let wanted = web && browser.takesOver(url.absoluteString, page: tab.url, mime: mime, size: size)
        if r.canShowMIMEType, !attached {
            let page = mime.map { ["text/html", "application/xhtml+xml", "text/xml", "application/xml"].contains($0.lowercased()) } ?? true
            guard r.isForMainFrame, wanted, !page, !posts else { return .allow }
        }
        // Only the page itself can get what it has made or what a form answers.
        if !web || posts { return .download }
        let name = r.response.suggestedFilename
        if BrowserModel.isTorrent(mime: mime, name: name) {
            browser.offer(torrent: url.absoluteString, name: name, size: size, picked: justPicked, tab: tab)
        } else {
            browser.offer(url.absoluteString, name: name, size: size, tab: tab)
        }
        if r.isForMainFrame { browser.settle(tab) }
        return .cancel
    }

    @objc(webView:navigationAction:didBecomeDownload:)
    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        // An address Prism can ask for itself; anything else only the page can give.
        let url = navigationAction.request.url
        let own = url.map(Address.isWeb) == true && navigationAction.request.httpMethod?.uppercased() != "POST"
        keep(download, own ? url?.absoluteString : nil)
    }

    @objc(webView:navigationResponse:didBecomeDownload:)
    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) { keep(download, nil) }

    private func keep(_ download: WKDownload, _ url: String?) {
        guard let tab else { return download.cancel { _ in } }
        browser.keep(download, url: url, picked: justPicked, tab: tab)
    }

    @objc(webView:didStartProvisionalNavigation:)
    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        // A page that is still in memory comes back without an answer of the site.
        refused = nil
    }

    @objc(webView:didCommitNavigation:)
    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        guard let tab else { return }
        tab.dropAsks()
        tab.failure = nil
        tab.crashed = false
        tab.atStart = false
        tab.forgetFinds()
        tab.painted = true
        lastOffset = view.scrollView.contentOffset.y
        travelled = 0
    }

    @objc(webView:didFinishNavigation:)
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        visited(after: 300)
        guard let tab else { return }
        browser.pictured(tab, after: 700)
        if let code = refused { Task { await blank(code) } }
    }

    /// Nothing to read, to see or to tap, and no script that could still bring it. What isn't a page of its
    /// own (XML, a drawing) has no body: then all its text counts.
    nonisolated static let empty = """
    (() => { const d = document, b = d.body, r = d.documentElement;
      if (d.scripts.length || !r) return !r;
      if (!b) return r.localName === 'html' && !r.textContent.trim();
      if ((b.innerText || '').trim() || b.querySelector('img,picture,svg,video,audio,canvas,iframe,frame,object,embed,input,button,select,textarea,a[href]')) return false;
      return b.localName !== 'frameset' && ![r, b, ...b.querySelectorAll('*')].some(e => getComputedStyle(e).backgroundImage !== 'none') })()
    """

    /// The site has answered with an error. Most of them have a page for it; where there is nothing at all,
    /// Prism says it instead of an empty white screen.
    private func blank(_ code: Int) async {
        let at = view.url
        let ask = Self.empty
        var empty: Bool?
        // Right after the page it may not be able to answer yet.
        for wait in [0, 200, 800] where empty == nil {
            if wait > 0 { try? await Task.sleep(for: .milliseconds(wait)) }
            empty = try? await view.evaluateJavaScript(ask) as? Bool
        }
        // The next page takes the message away when it comes (`didCommit`).
        guard empty == true, refused == code, let tab, let at, view.url == at, tab.failure == nil else { return }
        tab.title = ""
        tab.forgetFinds()
        tab.failure = PageFailure(code: code, url: at.absoluteString)
        browser.changed()
    }

    @objc(webView:didFailProvisionalNavigation:withError:)
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        guard let tab, var failure = PageFailure(error, url: wanted.isEmpty ? tab.url : wanted) else { return }
        // Certificates have no way around; a site that has only plain http does.
        if tab.typed, [.refused, .slow, .lost, .unsafeConnection].contains(failure.kind) { failure.plain = Address.plain(failure.url) }
        tab.atStart = false
        tab.url = failure.url
        tab.title = ""
        tab.forgetFinds()
        tab.failure = failure
        browser.changed()
    }

    @objc(webViewWebContentProcessDidTerminate:)
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard let tab else { return }
        tab.dropAsks()
        tab.forgetFinds()
        appLog(level: "warn", message: "a page has crashed")
        browser.crashed(tab)
    }

    @objc(webView:didReceiveAuthenticationChallenge:completionHandler:)
    func webView(_ webView: WKWebView, didReceive challenge: URLAuthenticationChallenge, completionHandler: @escaping ChallengeAnswer) {
        let space = challenge.protectionSpace
        let asks = [NSURLAuthenticationMethodHTTPBasic, NSURLAuthenticationMethodHTTPDigest, NSURLAuthenticationMethodNTLM, NSURLAuthenticationMethodDefault]
        // Certificates are judged by the system, and its no is final.
        guard let tab, asks.contains(space.authenticationMethod) else { return completionHandler(.performDefaultHandling, nil) }
        let safe = space.protocol?.lowercased() == "https" || space.receivesCredentialSecurely
        let keep: URLCredential.Persistence = .forSession
        tab.ask(PageAsk(.login(realm: space.realm ?? "", safe: safe, again: challenge.previousFailureCount > 0), host: space.host) { answer in
            if case .login(let name, let password) = answer {
                completionHandler(.useCredential, URLCredential(user: name, password: password, persistence: keep))
            } else {
                completionHandler(.performDefaultHandling, nil)
            }
        })
    }
}

// ----- what pages ask

extension WebPage: WKUIDelegate {
    @objc(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:)
    func webView(
        _ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for action: WKNavigationAction, windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        guard let tab else { return nil }
        let url = action.request.url
        if let url, !Address.isWeb(url), !["about", "blob", ""].contains(url.scheme?.lowercased() ?? "") {
            _ = decide(action)
            return nil
        }
        // A page can "tap" its own links, so only a real touch counts. VoiceOver opens links without one.
        let touched = assisted(action) || Date().timeIntervalSince(view.touchedAt) < 1.5
        view.useTouch()
        return browser.window(from: tab, url: url?.absoluteString ?? "", touched: touched, configuration: configuration)
    }

    @objc(webViewDidClose:)
    func webViewDidClose(_ webView: WKWebView) {
        // Only a window a page has opened can close itself.
        if let tab, tab.opener != nil { browser.close(tab, undo: false) }
    }

    /// nil: the page has asked too often and nobody wants to hear it.
    private func dialog(_ kind: PageAsk.Kind, _ frame: WKFrameInfo, reply: @escaping (PageAsk.Answer) -> Void) {
        guard let tab else { return reply(.no) }
        let turn = tab.dialogs.ask()
        guard turn.show else { return reply(.no) }
        let host = frame.securityOrigin.host
        tab.ask(PageAsk(kind, host: host.isEmpty ? tab.host : host, often: turn.often, reply: reply))
    }

    @objc(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:)
    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping AlertAnswer) {
        dialog(.alert(message), frame) { _ in completionHandler() }
    }

    @objc(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:)
    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping ConfirmAnswer) {
        dialog(.confirm(message), frame) { answer in
            if case .yes = answer { completionHandler(true) } else { completionHandler(false) }
        }
    }

    @objc(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:)
    func webView(
        _ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?, initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping PromptAnswer
    ) {
        dialog(.prompt(prompt, was: defaultText ?? ""), frame) { answer in
            if case .text(let text) = answer { completionHandler(text) } else { completionHandler(nil) }
        }
    }

    @objc(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:)
    func webView(
        _ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin, initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType,
        decisionHandler: @escaping MediaAnswer
    ) {
        guard let tab else { return decisionHandler(.deny) }
        browser.askMedia(host: origin.host, camera: type != .microphone, microphone: type != .camera, tab: tab) { decisionHandler($0 ? .grant : .deny) }
    }

    @objc(webView:contextMenuConfigurationForElement:completionHandler:)
    func webView(_ webView: WKWebView, contextMenuConfigurationForElement info: WKContextMenuElementInfo, completionHandler: @escaping MenuAnswer) {
        guard let tab else { return completionHandler(nil) }
        var on = tab.touched
        if let link = info.linkURL?.absoluteString { on.link = link }
        let list = browser.menu(for: on, tab: tab)
        guard !list.isEmpty else { return completionHandler(nil) }
        completionHandler(UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { _ in UIMenu(title: on.link ?? on.picture ?? "", children: list) })
    }
}

// ----- the script

/// Hears the script in every page. It holds nothing, so web views can go.
final class PageEars: NSObject, WKScriptMessageHandler {
    weak var browser: BrowserModel?

    @objc(userContentController:didReceiveScriptMessage:)
    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let page = (message.webView as? PrismWebView)?.page, let tab = page.tab, let browser else { return }
        let said = message.body as? [String: Any]
        #if ISIM
        // Its touches are events made by a script.
        if said?["real"] != nil { page.view.pressed() }
        if said?["picked"] != nil { page.view.picked() }
        #else
        if said?["real"] as? Bool == true { page.view.pressed() }
        if said?["picked"] as? Bool == true { page.view.picked() }
        #endif
        if let report = PageReport(message.body) {
            tab.heard(report, site: browser.hasVideos) { await browser.finds(on: $0, title: $1, links: $2) }
        } else if let touched = TouchedElement(message.body) {
            tab.touched = touched
        } else if let gone = said?["gone"] as? String {
            tab.gone(frame: gone)
        }
    }
}
