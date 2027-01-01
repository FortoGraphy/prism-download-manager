import PrismShared
import SwiftUI
import WebKit

/// Whether Prism Browser is signed in to YouTube. Only the names of the cookies are looked at, never what is
/// in them.
@Observable
final class GoogleAccount {
    typealias Name = (name: String, domain: String)
    static let shared = GoogleAccount()

    private(set) var on = false
    /// Tabs opened from its panel: there YouTube is a page of the browser, not something for Prism Tube.
    @ObservationIgnored var tabs: Set<String> = []
    @ObservationIgnored private let names: () async -> [Name]

    init(names: @escaping () async -> [Name] = GoogleAccount.kept) { self.names = names }

    func look() async {
        let now = Self.isSignedIn(await names())
        if now != on { on = now }
    }

    private static func kept() async -> [Name] {
        await WKWebsiteDataStore.default().httpCookieStore.allCookies().map { ($0.name, $0.domain) }
    }

    nonisolated static func isSignedIn(_ cookies: [Name]) -> Bool {
        cookies.contains { $0.name == "LOGIN_INFO" && ("." + $0.domain.lowercased()).hasSuffix(".youtube.com") }
    }

    /// A site the sign-in is kept for. Google signs in to its site for the country too: google.cz, google.co.uk.
    nonisolated static func owns(_ host: String) -> Bool {
        let parts = host.lowercased().split(separator: ".").map(String.init)
        if parts.suffix(2) == ["youtube", "com"] { return true }
        guard let at = parts.lastIndex(of: "google") else { return false }
        let end = parts[(at + 1)...]
        return end.count == 1 && (end.last == "com" || end.last?.count == 2) || end.count == 2 && ["co", "com"].contains(end.first) && end.last?.count == 2
    }

    enum Page: String, CaseIterable {
        case home = "", subscriptions = "feed/subscriptions", history = "feed/history", playlists = "feed/playlists"

        var url: String { "https://m.youtube.com/" + rawValue }
    }

    /// Google's own page; from there it goes on to YouTube.
    static let signIn = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fm.youtube.com%2F"
}

/// YouTube in the browser with the user's account, for those who want it. Prism Tube stays without one.
struct AccountPanel: View {
    let browser: BrowserModel
    @State private var ask: Confirmation?
    @Environment(\.theme) private var theme

    var body: some View {
        let on = browser.account.on
        Panel(t("YouTube with your account")) {
            if on {
                VStack(spacing: 0) {
                    row(t("For you"), "home", .home)
                    InsetLine()
                    row(t("Subscriptions"), "play", .subscriptions)
                    InsetLine()
                    row(t("Watch history"), "history", .history)
                    InsetLine()
                    row(t("Your playlists"), "playlist", .playlists)
                }
            } else {
                Text(t("Optional. You sign in on Google's own page in Prism Browser. Prism never sees your password and the sign-in stays on this device.")).type(.body)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(t("Google sometimes refuses to sign you in in other browsers. Prism doesn't go around that.")).type(.caption).foregroundStyle(theme.text2)
            }
        } footer: {
            if on {
                ActionButton(t("Sign out"), kind: .danger, wide: true) {
                    ask = Confirmation(title: t("Sign out of Google and YouTube?"), text: t("Their cookies and saved data are deleted from Prism Browser. Nothing changes in your account."), button: t("Sign out")) { _ in await browser.signOut() }
                }
                .accessibilityIdentifier("account.out")
            } else {
                VStack(spacing: 8) {
                    ActionButton(t("Sign in with Google"), icon: "user", wide: true) { browser.openAccount(GoogleAccount.signIn) }.accessibilityIdentifier("account.in")
                    ActionButton(t("Bring subscriptions without an account"), icon: "import", kind: .secondary, wide: true) { browser.leave { TubeDesk.shared.go(.account) } }
                        .accessibilityIdentifier("account.import")
                }
            }
        }
        .task { await browser.account.look() }
        .confirmation($ask)
    }

    private func row(_ title: String, _ icon: String, _ page: GoogleAccount.Page) -> some View {
        ListRow(title, icon: icon) { browser.openAccount(page.url) }.accessibilityIdentifier("account.\(page)")
    }
}

/// The same in Prism Tube, for who is signed in: what YouTube picks for the account is only there.
struct AccountCard: View {
    private let browser = BrowserModel.shared
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            if browser.account.on {
                Card(padding: 14) {
                    VStack(alignment: .leading, spacing: 12) {
                        HStack(spacing: 12) {
                            IconTile("user", side: 40)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(t("YouTube with your account")).type(.strong)
                                Text(t("Opens in Prism Browser")).type(.caption).foregroundStyle(theme.text2)
                            }
                        }
                        .accessibilityElement(children: .combine)
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 10) { buttons }
                            VStack(spacing: 10) { buttons }
                        }
                    }
                }
                .padding(.top, 18)
            }
        }
        .task { await browser.account.look() }
    }

    @ViewBuilder private var buttons: some View {
        ActionButton(t("For you"), icon: "home", kind: .secondary, small: true, wide: true) { browser.openAccount(.home) }.accessibilityIdentifier("tube.account.home")
        ActionButton(t("Subscriptions"), icon: "play", kind: .secondary, small: true, wide: true) { browser.openAccount(.subscriptions) }.accessibilityIdentifier("tube.account.subscriptions")
    }
}

/// The way to it on the start page. A dot says that somebody is signed in.
struct AccountButton: View {
    let browser: BrowserModel
    @Environment(\.theme) private var theme

    var body: some View {
        let on = browser.account.on
        IconButton("user", t("Account")) { browser.sheet = .account }
            .overlay(alignment: .topTrailing) {
                if on { Circle().fill(theme.accent).frame(width: 9, height: 9).overlay(Circle().stroke(theme.page, lineWidth: 2)).offset(x: -8, y: 8).allowsHitTesting(false) }
            }
            .accessibilityValue(on ? t("Signed in") : "")
            .accessibilityIdentifier("browser.account")
            // The start page comes again after every page, also after the one where the user has signed in.
            .task { await browser.account.look() }
    }
}
