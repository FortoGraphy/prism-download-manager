import Foundation

/// Addresses that open Prism: `prism://…`. Anyone can open them, so they only ever lead to a
/// screen or offer something; nothing starts, changes or is deleted by an address alone.
public enum PrismLink: Equatable, Sendable {
    /// Something waits in the inbox.
    case inbox(String)
    /// Offer to download this text or link.
    case add(String)
    /// The Share extension hands something over; it starts when `SharedLink.genuine` says yes.
    case shared(SharedLink)
    /// A download in the list.
    case item(String)
    case downloads
    case files
    case browser(String?)
    /// Prism Send, with the address of a device from its QR code.
    case send(String?)
    case settings(String?)

    public static let scheme = "prism"

    public init?(_ url: URL) {
        guard url.scheme?.lowercased() == Self.scheme, let c = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return nil }
        let id = String(c.path.drop { $0 == "/" })
        func query(_ name: String) -> String? {
            c.queryItems?.first { $0.name == name }?.value.flatMap { $0.isEmpty ? nil : String($0.prefix(65536)) }
        }
        switch c.host?.lowercased() {
        case "inbox": self = .inbox(id)
        case "add", "download":
            guard let text = query("url") ?? query("text") else { return nil }
            self = .add(text)
        case "share":
            guard !id.isEmpty else { return nil }
            self = .shared(SharedLink(id: id, text: query("url") ?? "", title: query("title"), time: query("time").flatMap { Int($0) } ?? 0, proof: query("proof") ?? ""))
        case "item":
            guard !id.isEmpty else { return nil }
            self = .item(id)
        case "downloads", "", nil: self = .downloads
        case "files": self = .files
        case "browser": self = .browser(query("url"))
        case "send": self = .send(id.isEmpty ? nil : id)
        case "settings": self = .settings(id.isEmpty ? nil : id)
        default: return nil
        }
    }

    public var url: URL? {
        var c = URLComponents()
        c.scheme = Self.scheme
        switch self {
        case .inbox(let id): (c.host, c.path) = ("inbox", "/" + id)
        case .add(let text): (c.host, c.queryItems) = ("add", [URLQueryItem(name: "url", value: text)])
        case .shared(let s):
            (c.host, c.path) = ("share", "/" + s.id)
            c.queryItems = [("url", s.text.isEmpty ? nil : s.text), ("title", s.title), ("time", String(s.time)), ("proof", s.proof)]
                .compactMap { name, value in value.map { URLQueryItem(name: name, value: $0) } }
        case .item(let id): (c.host, c.path) = ("item", "/" + id)
        case .downloads: c.host = "downloads"
        case .files: c.host = "files"
        case .browser(let url): (c.host, c.queryItems) = ("browser", url.map { [URLQueryItem(name: "url", value: $0)] })
        case .send(let address): (c.host, c.path) = ("send", address.map { "/" + $0 } ?? "")
        case .settings(let section): (c.host, c.path) = ("settings", section.map { "/" + $0 } ?? "")
        }
        return c.url
    }
}
