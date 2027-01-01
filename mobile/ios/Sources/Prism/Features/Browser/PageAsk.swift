import Foundation
import Observation
import PrismCore
import PrismShared
import WebKit

/// Something a page asks, or Prism about it: its own dialogs, a sign-in, the camera, another app.
/// It covers only the page. The tab can be left or closed, and then the answer is no.
final class PageAsk: Identifiable {
    enum Kind {
        case alert(String)
        case confirm(String)
        case prompt(String, was: String)
        /// HTTP sign-in. `again`: the last name and password weren't right.
        case login(realm: String, safe: Bool, again: Bool)
        case media(camera: Bool, microphone: Bool)
        /// The page wants to open another app.
        case app(URL)
        /// Files the page gives. Nothing of them comes before the answer.
        case files(FileWishes)
    }

    enum Answer {
        case no
        /// Nobody answered: the page or its tab is gone.
        case gone
        case yes
        case text(String)
        case login(name: String, password: String)
        /// The files, and what about mobile data.
        case take(MobileAnswer)
    }

    let id = UUID()
    let kind: Kind
    /// Who asks.
    let host: String
    /// The page asks again and again, so it can be told to stop.
    let often: Bool
    private var reply: ((Answer) -> Void)?

    init(_ kind: Kind, host: String, often: Bool = false, reply: @escaping (Answer) -> Void) {
        self.kind = kind
        self.host = host
        self.often = often
        self.reply = reply
    }

    /// WebKit wants exactly one answer.
    func answer(_ a: Answer) {
        let r = reply
        reply = nil
        r?(a)
    }

    var isDialog: Bool {
        switch kind {
        case .alert, .confirm, .prompt: true
        default: false
        }
    }
}

/// A file a page wants to give: its name, its size and who has it, and what to do with the answer.
struct FileWish {
    /// The same one asked for again isn't another one.
    let key: String
    let name: String
    let size: UInt64?
    let host: String
    /// A torrent: a yes leads to the choice of its files.
    var torrent = false
    /// One of them is called, once.
    let take: (MobileAnswer) -> Void
    var leave: () -> Void = {}
}

/// All files one question is about: a page that sends more of them asks once.
@Observable
final class FileWishes {
    private(set) var list: [FileWish]
    private static let most = 50

    init(_ first: FileWish) { list = [first] }

    func add(_ wish: FileWish) {
        guard list.count < Self.most, !list.contains(where: { $0.key == wish.key }) else { return wish.leave() }
        list.append(wish)
    }

    /// Only a torrent: nothing is downloaded by the card yet.
    var isTorrent: Bool { list.allSatisfy(\.torrent) }

    /// All of them together; nil when one of them doesn't say.
    var size: UInt64? { list.reduce(UInt64?(0)) { all, wish in
        guard let all, let size = wish.size else { return nil }
        return all &+ size
    } }
}

/// After a no the page isn't heard again until the user taps something on it.
nonisolated struct FileGuard: Equatable, Sendable {
    private var refused: Date?

    func asks(picked: Date) -> Bool { refused.map { picked > $0 } ?? true }
    mutating func refuse(now: Date = Date()) { refused = now }
    /// The user went elsewhere themselves.
    mutating func reset() { refused = nil }
}

/// Stops a page that opens one dialog after another.
struct DialogGuard {
    private var times: [Date] = []
    private(set) var silent = false

    /// Whether another dialog may show, and whether to offer that it's the last one.
    mutating func ask(now: Date = Date()) -> (show: Bool, often: Bool) {
        guard !silent else { return (false, false) }
        times = times.filter { now.timeIntervalSince($0) < 30 } + [now]
        return (true, times.count > 2)
    }

    mutating func silence() { silent = true }
    /// The user went to another page themselves.
    mutating func reset() { self = DialogGuard() }
}

/// Why a page isn't here. Our own page instead of an empty one.
struct PageFailure: Equatable {
    enum Kind: Equatable {
        case offline, unknownSite, refused, slow, lost, certificate, unsafeConnection, tooManyRedirects, badAddress, other
        /// The site has answered with an error and nothing to read.
        case missing, closed, broken
    }

    var kind: Kind
    var url: String
    var detail: String?
    /// The site may still speak plain http; only for an address typed without "https".
    var plain: String?

    /// With which the site answered, and nothing else.
    var code: Int?

    init(code: Int, url: String) {
        self.url = url
        self.code = code
        detail = "HTTP \(code)"
        kind = switch code {
        case 404, 410: .missing
        case 401, 403, 451: .closed
        case 408, 504: .slow
        case 429, 500...599: .broken
        default: .other
        }
    }

    /// nil: not a failure (the user stopped it, or the page became a download).
    init?(_ error: any Error, url: String) {
        let e = error as NSError
        self.url = (e.userInfo[NSURLErrorFailingURLStringErrorKey] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? url
        detail = "\(e.localizedDescription) (\(e.domain) \(e.code))"
        // 102: the load became a download. 204: something else plays it.
        if e.domain == "WebKitErrorDomain" || e.domain == WKErrorDomain {
            if [102, 204].contains(e.code) { return nil }
            kind = [101].contains(e.code) ? .badAddress : .other
            return
        }
        switch e.code {
        case NSURLErrorCancelled, NSURLErrorUserCancelledAuthentication: return nil
        // -1018 and -1020: no roaming, no mobile data for Prism.
        case NSURLErrorNotConnectedToInternet, -1018, -1020: kind = .offline
        case NSURLErrorCannotFindHost, NSURLErrorDNSLookupFailed: kind = .unknownSite
        case NSURLErrorCannotConnectToHost: kind = .refused
        case NSURLErrorTimedOut: kind = .slow
        case NSURLErrorNetworkConnectionLost: kind = .lost
        case NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasUnknownRoot,
             NSURLErrorServerCertificateNotYetValid, NSURLErrorClientCertificateRejected, NSURLErrorClientCertificateRequired: kind = .certificate
        case NSURLErrorSecureConnectionFailed: kind = .unsafeConnection
        case NSURLErrorHTTPTooManyRedirects: kind = .tooManyRedirects
        case NSURLErrorBadURL, NSURLErrorUnsupportedURL: kind = .badAddress
        default: kind = .other
        }
    }

    var icon: String {
        switch kind {
        case .certificate, .unsafeConnection: "lock-open"
        case .offline: "wifi"
        default: "warning"
        }
    }

    var title: String {
        switch kind {
        case .offline: t("You're offline")
        case .unknownSite: t("This site can't be found")
        case .refused: t("The site doesn't answer")
        case .slow: t("The site doesn't answer")
        case .lost: t("The page couldn't be loaded")
        case .certificate, .unsafeConnection: t("The connection isn't safe")
        case .tooManyRedirects: t("The page only sends you around")
        case .badAddress: t("The page couldn't be loaded")
        case .other: t("The page couldn't be loaded")
        case .missing: t("This page isn't here")
        case .broken: t("The site is having trouble")
        case .closed: t("The site doesn't let you in here")
        }
    }

    var text: String {
        let host = Address.host(url)
        return switch kind {
        case .offline: t("Connect to Wi-Fi or turn mobile data on, then load the page again.")
        case .unknownSite: t("Check the address, whether there isn't a mistake in it.")
        case .refused: t("It may be only for a while. Try it again later.")
        case .slow: t("The site or your connection is too slow now.")
        case .lost: t("It may be only for a while. Try it again later.")
        case .certificate: t("The site didn't prove that it really is {site}, so Prism stopped the page. Somebody could read what you send, or give you something else. It's often a mistake of the site or a wrong date in the device.", ["site": host])
        case .unsafeConnection: t("A safe connection to {host} can't be made, so Prism doesn't open it.", ["host": host])
        case .tooManyRedirects: t("It keeps sending you from one address to another. Clearing its cookies may help.")
        case .badAddress: t("Check the address, whether there isn't a mistake in it.")
        case .missing: t("The site doesn't have anything at this address. It may have been moved or deleted.")
        case .closed: t("You may have to sign in first, or the page isn't for everybody.")
        case .other, .broken: t("It may be only for a while. Try it again later.")
        }
    }
}
