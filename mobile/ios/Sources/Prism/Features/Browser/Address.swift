import Foundation
import PrismCore
import PrismShared

/// Reading addresses for people.
nonisolated enum Address {
    /// "wikipedia.org": without "www.", as people say it.
    static func host(_ url: String) -> String {
        guard let host = URLComponents(string: url)?.host?.lowercased(), !host.isEmpty else { return String(url.prefix(60)) }
        return host.hasPrefix("www.") && host.count > 4 ? String(host.dropFirst(4)) : host
    }

    /// What stands in the bar over the page: with the port when it isn't the usual one.
    static func shown(_ url: String) -> String {
        let port = URLComponents(string: url)?.port
        return port.map { "\(host(url)):\($0)" } ?? host(url)
    }

    /// The name in a magnet link.
    static func magnet(_ url: String) -> String? {
        guard url.lowercased().hasPrefix("magnet:"), let parts = URLComponents(string: url)?.queryItems else { return nil }
        return parts.first { $0.name.lowercased() == "dn" }?.value.map { $0.replacingOccurrences(of: "+", with: " ") }.flatMap { $0.isEmpty ? nil : $0 }
    }

    static func isWeb(_ url: URL) -> Bool { ["http", "https"].contains(url.scheme?.lowercased() ?? "") }

    static func isSafe(_ url: String) -> Bool { url.lowercased().hasPrefix("https://") }

    /// The letter on its tile.
    static func letter(_ url: String, title: String = "") -> String {
        let name = title.trimmingCharacters(in: .whitespacesAndNewlines).first(where: { $0.isLetter || $0.isNumber })
        return (name ?? site(host(url)).first ?? "?").uppercased()
    }

    /// The name of the site without what stands before and after it: "wikipedia" of cs.wikipedia.org,
    /// "bbc" of news.bbc.co.uk.
    static func site(_ host: String) -> String {
        let parts = host.split(separator: ".").map(String.init)
        guard parts.count > 2, !parts.allSatisfy({ Int($0) != nil }) else { return host }
        let two = parts[parts.count - 1].count == 2 && ["co", "com", "org", "net", "gov", "ac", "edu"].contains(parts[parts.count - 2])
        return parts[max(0, parts.count - (two ? 3 : 2))]
    }

    /// The same site always has the same of the seven colours.
    static func colour(_ url: String) -> Int {
        Int(host(url).utf8.reduce(UInt32(5381)) { $0 &* 33 &+ UInt32($1) } % 7)
    }

    static func isYouTube(_ url: String) -> Bool {
        let h = host(url)
        return h == "youtu.be" || h == "youtube.com" || h.hasSuffix(".youtube.com")
    }

    /// A playlist or a channel of YouTube, which is taken as one.
    static func isPlaylist(_ url: String) -> Bool {
        guard isYouTube(url), let first = URL(string: url)?.pathComponents.dropFirst().first else { return false }
        return first == "playlist" || first.hasPrefix("@") || ["channel", "c", "user"].contains(first)
    }

    /// The same page, whatever part of it is shown.
    static func page(_ url: String) -> String { String(url.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false).first ?? "") }

    /// "https://example.com" as "http://example.com"; nil for anything else.
    static func plain(_ url: String) -> String? {
        guard isSafe(url) else { return nil }
        return "http://" + url.dropFirst("https://".count)
    }

    /// The Cookie header the browser would send to `url`: the site's own, not expired, and those
    /// only for safe connections only there.
    static func cookies(_ all: [HTTPCookie], for url: URL, now: Date = Date()) -> String? {
        guard let host = url.host?.lowercased() else { return nil }
        let path = url.path.isEmpty ? "/" : url.path
        let fitting = all.filter { c in
            if let until = c.expiresDate, until <= now { return false }
            if c.isSecure, url.scheme?.lowercased() != "https" { return false }
            let domain = c.domain.lowercased()
            let own = domain.hasPrefix(".") ? host == domain.dropFirst() || host.hasSuffix(domain) : host == domain
            guard own else { return false }
            return path == c.path || c.path == "/" || path.hasPrefix(c.path.hasSuffix("/") ? c.path : c.path + "/")
        }
        // Longer paths first, as browsers do.
        let list = fitting.sorted { $0.path.count > $1.path.count }.map { "\($0.name)=\($0.value)" }
        return list.isEmpty ? nil : list.joined(separator: "; ")
    }
}
