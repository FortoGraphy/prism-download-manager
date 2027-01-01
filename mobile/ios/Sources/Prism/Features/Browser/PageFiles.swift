import Foundation
#if !ISIM
import Network
#endif
import PrismCore
import PrismShared
import SwiftUI
import UIKit
import WebKit

/// The pictures in the grid of tabs, on the disk. The system may delete them; then they are made
/// again. Private tabs never come here.
nonisolated final class PageShots: Sendable {
    static let shared = PageShots(folder: URL.cachesDirectory.appending(path: "browser-tabs", directoryHint: .isDirectory))

    private let folder: URL
    private let line = DispatchQueue(label: "prism.browser.shots", qos: .utility)

    init(folder: URL) { self.folder = folder }

    private func file(_ id: String) -> URL { folder.appending(path: "\(id.filter { $0.isLetter || $0.isNumber || $0 == "-" }).jpg") }

    func save(_ image: UIImage, id: String) {
        line.async { [self] in
            guard let data = image.jpegData(compressionQuality: 0.7) else { return }
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try? data.write(to: file(id), options: .atomic)
        }
    }

    func read(_ id: String) async -> UIImage? {
        await withCheckedContinuation { done in
            line.async { [self] in
                let image = (try? Data(contentsOf: file(id))).flatMap { UIImage(data: $0) }
                // Unpacked here, not while the grid scrolls.
                done.resume(returning: image?.preparingForDisplay() ?? image)
            }
        }
    }

    func remove(_ id: String) {
        line.async { [self] in try? FileManager.default.removeItem(at: file(id)) }
    }

    /// What closed tabs left behind when Prism ended before it could be deleted.
    func tidy(keep: Set<String>) {
        line.async { [self] in
            let names = Set(keep.map { file($0).lastPathComponent })
            for old in (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? [] where !names.contains(old) {
                try? FileManager.default.removeItem(at: folder.appending(path: old))
            }
        }
    }
}

/// Files only the page can give, saved by the web view itself: something the page has made
/// (`blob:`, `data:`) or an answer to a form. Then the core takes them into the list. The web view
/// waits with all of it until the user has seen the name and the size and said yes.
final class PageKeeper: NSObject, WKDownloadDelegate {
    weak var browser: BrowserModel?
    private struct Running {
        let download: WKDownload
        /// Prism can get it by itself.
        let url: String?
        let picked: Bool
        let page: String
        let isPrivate: Bool
        weak var tab: BrowserTab?
        var file: URL?
        var name = ""
        /// The user has said yes, and the web view saves it.
        var taken = false
    }

    private var running: [ObjectIdentifier: Running] = [:]

    func keep(_ download: WKDownload, url: String?, picked: Bool, page: String, isPrivate: Bool, tab: BrowserTab) {
        running[ObjectIdentifier(download)] = Running(download: download, url: url, picked: picked, page: page, isPrivate: isPrivate, tab: tab)
        download.delegate = self
    }

    #if ISIM
    typealias PlaceAnswer = (URL?) -> Void
    #else
    typealias PlaceAnswer = @MainActor @Sendable (URL?) -> Void
    #endif

    @objc(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:)
    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String, completionHandler: @escaping PlaceAnswer) {
        let id = ObjectIdentifier(download)
        guard let one = running[id], let browser, let tab = one.tab else {
            running[id] = nil
            return completionHandler(nil)
        }
        let name = Self.name(suggestedFilename), torrent = BrowserModel.isTorrent(mime: response.mimeType, name: suggestedFilename)
        let size = response.expectedContentLength > 0 ? UInt64(response.expectedContentLength) : nil
        if let url = one.url {
            // Prism asks the server itself: then it can go on after a pause.
            running[id] = nil
            completionHandler(nil)
            if torrent { browser.offer(torrent: url, name: name, size: size, picked: one.picked, tab: tab) } else { browser.offer(url, name: name, size: size, tab: tab) }
            return
        }
        // A small file with a torrent is only what its own question needs.
        if torrent, one.picked, size ?? .max < 20 << 20 { return save(id, name, completionHandler) }
        browser.offer(FileWish(
            key: "\(name) \(size ?? 0) \(id.hashValue)", name: name, size: size, host: tab.host, torrent: torrent,
            take: { [weak self] _ in self?.save(id, name, completionHandler) },
            leave: { [weak self] in
                self?.running[id] = nil
                completionHandler(nil)
            }
        ), tab: tab)
    }

    private func save(_ id: ObjectIdentifier, _ name: String, _ completionHandler: @escaping PlaceAnswer) {
        // The page gave up while the question was open.
        guard running[id] != nil else { return completionHandler(nil) }
        running[id]?.taken = true
        browser?.keeps()
        // A folder of its own: the file mustn't exist yet, and the page chooses the name.
        let folder = FileManager.default.temporaryDirectory.appending(path: "page-\(UUID().uuidString)", directoryHint: .isDirectory)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        } catch {
            completionHandler(nil)
            return end(id, error: error)
        }
        let file = folder.appending(path: name)
        running[id]?.file = file
        running[id]?.name = name
        completionHandler(file)
    }

    static func name(_ given: String) -> String {
        let last = given.split(whereSeparator: { "/\\:".contains($0) }).last.map(String.init) ?? ""
        let clean = last.trimmingCharacters(in: CharacterSet(charactersIn: ". ").union(.controlCharacters))
        return clean.isEmpty ? "download" : String(clean.suffix(120))
    }

    @objc(downloadDidFinish:)
    func downloadDidFinish(_ download: WKDownload) { end(ObjectIdentifier(download), error: nil) }

    @objc(download:didFailWithError:resumeData:)
    func download(_ download: WKDownload, didFailWithError error: any Error, resumeData: Data?) { end(ObjectIdentifier(download), error: error) }

    private func end(_ id: ObjectIdentifier, error: (any Error)?) {
        guard let one = running.removeValue(forKey: id) else { return }
        if error != nil, let file = one.file { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) }
        browser?.kept(error == nil ? one.file : nil, name: one.name, page: one.page, isPrivate: one.isPrivate, taken: one.taken, error: error)
    }
}

#if !ISIM
/// The proxy from Settings, as web views want it. The phone's own proxy is used by itself.
nonisolated struct PageProxy {
    let configuration: ProxyConfiguration

    init?(_ json: String) {
        guard let p = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any], let mode = p["mode"] as? String,
              ["http", "socks5"].contains(mode.lowercased()), let (host, port) = Self.place(p["address"] as? String ?? "", mode: mode.lowercased()) else { return nil }
        let end = NWEndpoint.hostPort(host: NWEndpoint.Host(host), port: port)
        var c = mode.lowercased() == "socks5" ? ProxyConfiguration(socksv5Proxy: end) : ProxyConfiguration(httpCONNECTProxy: end)
        if let user = p["username"] as? String, !user.isEmpty { c.applyCredential(username: user, password: p["password"] as? String ?? "") }
        func hosts(_ key: String) -> [String] { (p[key] as? [String] ?? []).map { $0.hasPrefix("*.") ? String($0.dropFirst(2)) : $0 } }
        c.excludedDomains = hosts("bypass")
        if p["onlyListed"] as? Bool == true { c.matchDomains = hosts("onlyFor") }
        // Without the proxy pages would show who asks.
        c.allowFailover = false
        configuration = c
    }

    static func place(_ address: String, mode: String) -> (String, NWEndpoint.Port)? {
        let text = address.contains("://") ? address : "\(mode)://\(address)"
        guard let c = URLComponents(string: text), let host = c.host, !host.isEmpty else { return nil }
        return NWEndpoint.Port(rawValue: UInt16(clamping: c.port ?? (mode == "socks5" ? 1080 : 8080))).map { (host, $0) }
    }
}
#endif

/// The system's own sheet for sharing.
enum SharePanel {
    static func show(_ items: [Any]) {
        guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first(where: { $0.activationState == .foregroundActive })
            ?? UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first,
            var top = scene.windows.first(where: \.isKeyWindow)?.rootViewController ?? scene.windows.first?.rootViewController else { return }
        while let next = top.presentedViewController, !next.isBeingDismissed { top = next }
        let c = UIActivityViewController(activityItems: items, applicationActivities: nil)
        // On an iPad it needs a place to point at.
        c.popoverPresentationController?.sourceView = top.view
        c.popoverPresentationController?.sourceRect = CGRect(x: top.view.bounds.midX, y: top.view.bounds.maxY - 80, width: 1, height: 1)
        top.present(c, animated: true)
    }
}
