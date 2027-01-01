import AVFoundation
import Foundation
import PrismCore
import PrismShared
import UniformTypeIdentifiers

/// Answers the player's questions about a video whose picture and sound are separate: the
/// playlists come from the core (`hlsMaster`, `hlsMedia`), the pieces themselves the player reads
/// from their real addresses.
nonisolated final class StreamLoader: NSObject, AVAssetResourceLoaderDelegate, Sendable {
    static let scheme = "prism-hls"
    static let address = URL(string: "prism-hls://master/video.m3u8")!

    private let playback: Playback
    private let master: String
    /// The text of one stream's playlist.
    private let read: @Sendable (PlayStream) async throws -> String
    private let running = Locked<[ObjectIdentifier: Task<Void, Never>]>([:])
    /// Why a playlist didn't come. The player itself says only "unknown error".
    let trouble = Locked<Problem?>(nil)
    let queue = DispatchQueue(label: "prism.hls")

    init(_ playback: Playback, master: String, read: @escaping @Sendable (PlayStream) async throws -> String) {
        self.playback = playback
        self.master = master
        self.read = read
    }

    /// The request and its answers belong to `queue`; the task only carries them there.
    private struct Asked: @unchecked Sendable {
        let request: AVAssetResourceLoadingRequest
    }

    func resourceLoader(_: AVAssetResourceLoader, shouldWaitForLoadingOfRequestedResource request: AVAssetResourceLoadingRequest) -> Bool {
        guard let url = request.request.url, url.scheme == Self.scheme else { return false }
        if url.host == "master" {
            Self.answer(request, with: master)
            return true
        }
        guard let stream = stream(url) else { return false }
        let asked = Asked(request: request)
        let id = ObjectIdentifier(request)
        let task = Task { [weak self, read, queue] in
            do {
                let text = try await read(stream)
                queue.async {
                    if !asked.request.isCancelled { Self.answer(asked.request, with: text) }
                    self?.forget(id)
                }
            } catch {
                let problem = Problem(error)
                queue.async {
                    if let problem { self?.trouble.withLock { $0 = problem } }
                    if !asked.request.isCancelled { asked.request.finishLoading(with: URLError(.badServerResponse)) }
                    self?.forget(id)
                }
            }
        }
        running.withLock { $0[id] = task }
        return true
    }

    func resourceLoader(_: AVAssetResourceLoader, didCancel request: AVAssetResourceLoadingRequest) {
        running.withLock { $0.removeValue(forKey: ObjectIdentifier(request)) }?.cancel()
    }

    private func forget(_ id: ObjectIdentifier) { _ = running.withLock { $0.removeValue(forKey: id) } }

    /// "prism-hls://video/3.m3u8": the fourth quality's picture.
    func stream(_ url: URL) -> PlayStream? {
        guard let n = Int(url.deletingPathExtension().lastPathComponent), n >= 0 else { return nil }
        switch url.host {
        case "video": return n < playback.qualities.count ? playback.qualities[n].video : nil
        case "audio": return n < playback.sounds.count ? playback.sounds[n].audio : nil
        default: return nil
        }
    }

    private static let kind = UTType(mimeType: "application/vnd.apple.mpegurl")?.identifier ?? "public.m3u-playlist"

    private static func answer(_ request: AVAssetResourceLoadingRequest, with text: String) {
        let data = Data(text.utf8)
        if let info = request.contentInformationRequest {
            info.contentType = kind
            info.contentLength = Int64(data.count)
            info.isByteRangeAccessSupported = false
        }
        if let ask = request.dataRequest {
            let from = min(data.count, max(0, Int(ask.requestedOffset)))
            let to = ask.requestsAllDataToEndOfResource ? data.count : min(data.count, from + ask.requestedLength)
            if to > from { ask.respond(with: data.subdata(in: from..<to)) }
        }
        request.finishLoading()
    }
}

/// What the player opens for a `Playback`, and what has to live as long as it plays.
struct StreamAsset {
    let asset: AVURLAsset
    var loader: StreamLoader?
    var relay: Relay?
    /// Every quality is in it and the player changes them by itself.
    var adapts = false
}

extension StreamAsset {
    /// `quality`: the one the user picked; nil = the player's own choice up to what the settings
    /// ask for.
    static func make(_ p: Playback, quality: Int?, core: Core?) async throws -> StreamAsset {
        var relay: Relay?
        // The player has no proxy of its own, so its addresses go through a small server in the
        // phone that has one.
        if let proxy = p.proxy { relay = try await Relay.start(proxy: proxy, headers: p.headers) }
        func plain(_ address: String) throws -> AVURLAsset {
            guard let url = relay?.address(address) ?? URL(string: address) else { throw Self.unplayable }
            return AVURLAsset(url: url, options: relay == nil ? Self.options(p.headers) : nil)
        }

        if !p.live, let core, let master = hlsMaster(playback: p, only: quality.map { UInt32($0) }) {
            let loader = StreamLoader(p, master: master) { [relay] stream in
                let text = try await core.hlsMedia(stream: stream, headers: p.headers)
                return relay?.rewrite(text, of: stream.url) ?? text
            }
            let asset = AVURLAsset(url: StreamLoader.address, options: relay == nil ? Self.options(p.headers) : nil)
            asset.resourceLoader.setDelegate(loader, queue: loader.queue)
            return StreamAsset(asset: asset, loader: loader, relay: relay, adapts: quality == nil)
        }
        let picked = quality ?? Int(p.preferred)
        if p.qualities.indices.contains(picked), p.qualities[picked].withSound {
            return StreamAsset(asset: try plain(p.qualities[picked].video.url), relay: relay)
        }
        if let hls = p.hls { return StreamAsset(asset: try plain(hls), relay: relay, adapts: true) }
        if let any = p.qualities.first(where: \.withSound) { return StreamAsset(asset: try plain(any.video.url), relay: relay) }
        throw Self.unplayable
    }

    private static let unplayable = Problem(tk("This device can't play the video."), fix: .chooseQuality)

    /// The site answers only to who asked for the addresses, so these go with every request.
    private static func options(_ headers: [String: String]) -> [String: Any]? {
        guard !headers.isEmpty else { return nil }
        var out: [String: Any] = ["AVURLAssetHTTPHeaderFieldsKey": headers]
        if let agent = headers.first(where: { $0.key.lowercased() == "user-agent" })?.value { out["AVURLAssetHTTPUserAgentKey"] = agent }
        return out
    }
}
