import ImageIO
import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// Pictures from the web and from files, made small off the main thread and kept.
nonisolated final class Pictures: Sendable {
    static let shared = Pictures()

    private let cache = Locked(NSCache<NSString, UIImage>())
    private let session: URLSession
    /// So many read from the web at once: each may be large, and a list asks for all it shows.
    private let gate = Gate(4)

    private init() {
        let c = URLSessionConfiguration.default
        c.requestCachePolicy = .returnCacheDataElseLoad
        c.urlCache = URLCache(memoryCapacity: 4 << 20, diskCapacity: 60 << 20, directory: FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?.appendingPathComponent("Pictures"))
        c.timeoutIntervalForRequest = 20
        c.httpShouldSetCookies = false
        session = URLSession(configuration: c)
        cache.withLock { $0.totalCostLimit = 48 << 20 }
    }

    private func key(_ source: String, _ side: CGFloat) -> NSString { "\(Int(side)) \(source)" as NSString }

    func known(_ source: String, side: CGFloat) -> UIImage? { cache.withLock { $0.object(forKey: key(source, side)) } }

    /// `source`: an address or a path of a file. `side`: the longer side in pixels.
    func load(_ source: String, side: CGFloat) async -> UIImage? {
        if let image = known(source, side: side) { return image }
        let made: UIImage?
        if source.hasPrefix("/") {
            made = await Task.detached(priority: .utility) { Self.small(CGImageSourceCreateWithURL(URL(fileURLWithPath: source) as CFURL, nil), side) }.value
        } else {
            guard let url = URL(string: source), ["http", "https"].contains(url.scheme?.lowercased() ?? ""), await gate.enter() else { return nil }
            defer { gate.leave() }
            // Another row may have brought it meanwhile.
            if let image = known(source, side: side) { return image }
            guard let data = await fetch(url) else { return nil }
            made = await Task.detached(priority: .utility) { Self.small(CGImageSourceCreateWithData(data as CFData, nil), side) }.value
        }
        guard let made else { return nil }
        let cost = Int(made.size.width * made.size.height * made.scale * made.scale * 4)
        cache.withLock { $0.setObject(made, forKey: key(source, side), cost: cost) }
        return made
    }

    /// Only as much as a picture may have: a server can send without end.
    private func fetch(_ url: URL) async -> Data? {
        let most = 20 << 20
        guard let (bytes, answer) = try? await session.bytes(from: url), let http = answer as? HTTPURLResponse,
              (200..<300).contains(http.statusCode), http.expectedContentLength <= most
        else { return nil }
        var data = Data()
        do {
            for try await byte in bytes {
                data.append(byte)
                if data.count > most { return nil }
            }
        } catch {
            return nil
        }
        return data
    }

    /// Pictures with more points than this aren't opened; a small file can say it has any number.
    private static let mostPoints = 120_000_000.0

    private static func small(_ source: CGImageSource?, _ side: CGFloat) -> UIImage? {
        guard let source else { return nil }
        let about = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let points = [kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight].compactMap { (about?[$0] as? NSNumber)?.doubleValue }.reduce(1, *)
        guard points <= mostPoints else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: side,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary).map { UIImage(cgImage: $0) }
    }
}

/// The picture of a video, else the icon of the file's type.
struct Thumbnail: View {
    var picture: String?
    let icon: String
    let tint: String
    var width: CGFloat = 44
    var height: CGFloat = 44
    /// Seconds, in the corner of bigger pictures.
    var duration: Double?

    init(picture: String? = nil, icon: String, tint: String, width: CGFloat = 44, height: CGFloat = 44, duration: Double? = nil) {
        self.picture = picture
        // The core's sign of a torrent; everywhere else in the app it is this one.
        self.icon = icon == "magnet" ? "torrent" : icon
        self.tint = tint
        self.width = width
        self.height = height
        self.duration = duration
    }

    init(_ item: Item, width: CGFloat = 44, height: CGFloat = 44) {
        self.init(
            picture: item.media?.thumbnail, icon: item.icon, tint: item.tint, width: width, height: height, duration: item.media?.duration
        )
    }

    @Environment(\.theme) private var theme
    @Environment(\.displayScale) private var scale
    @State private var image: UIImage?

    var body: some View {
        let color = theme.type(tint)
        let shape = RoundedRectangle(cornerRadius: min(width, height) * 0.26, style: .continuous)
        ZStack {
            // On white, or the colour of a light tile would be mud on the grey page.
            if !theme.dark { shape.fill(theme.raised) }
            shape.fill(color.opacity(theme.dark ? 0.15 : 0.12))
            if let image = image ?? known {
                Image(uiImage: image).resizable().scaledToFill().frame(width: width, height: height).transition(.opacity)
            } else {
                Icon(icon, size: min(width, height) * 0.5, grows: false).foregroundStyle(color)
            }
        }
        .frame(width: width, height: height)
        .clipShape(shape)
        .overlay(shape.strokeBorder(image == nil ? color.opacity(0.3) : theme.border, lineWidth: 1))
        .overlay(alignment: .bottomTrailing) {
            if let duration, width >= 96 {
                Text(Format.clock(duration)).type(.tiny, digits: true).foregroundStyle(.white)
                    .padding(.horizontal, 6).padding(.vertical, 3)
                    .background(.black.opacity(0.78), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                    .padding(6)
            }
        }
        .accessibilityHidden(true)
        .task(id: picture) {
            // The one it had stays until the next is here.
            guard let picture else { return image = nil }
            if let known { return image = known }
            let made = await Pictures.shared.load(picture, side: side)
            if !Task.isCancelled { withAnimation(.easeOut(duration: 0.15)) { image = made } }
        }
    }

    private var side: CGFloat { max(width, height) * scale }
    private var known: UIImage? { picture.flatMap { Pictures.shared.known($0, side: side) } }
}
