import AVFoundation
import CryptoKit
import ImageIO
import PrismCore
import PrismShared
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// Small pictures of files: a moment of a video, a photo, the cover of music. Made away from the
/// main thread, two at a time, and kept on the disk in the folder the core keeps small.
nonisolated final class Previews: Sendable {
    static let shared = Previews(Folders.cache.appendingPathComponent("pictures", isDirectory: true))

    private let folder: URL
    private let memory = Locked(NSCache<NSString, UIImage>())
    /// Files without a picture, so that nobody looks into them again and again.
    private let nothing = Locked<Set<String>>([])
    private let gate = Gate(2)

    init(_ folder: URL) {
        self.folder = folder
        memory.withLock { $0.totalCostLimit = 48 << 20 }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    /// `changed`: when the file was changed; a new file under the same name has a new picture.
    private static func key(_ path: String, _ changed: Int64, _ side: CGFloat) -> String {
        // Without the folder of the app, which moves with every update.
        let name = path.hasPrefix(Folders.downloads.path) ? String(path.dropFirst(Folders.downloads.path.count)) : path
        let hash = SHA256.hash(data: Data("\(name)|\(changed)".utf8)).prefix(12).map { String(format: "%02x", $0) }.joined()
        return "file-\(hash)-\(bucket(side))"
    }

    /// Only a few sizes, so a rotation doesn't make everything again.
    private static func bucket(_ side: CGFloat) -> Int { side <= 180 ? 180 : side <= 600 ? 600 : 1200 }

    func known(_ path: String, changed: Int64 = 0, side: CGFloat) -> UIImage? {
        memory.withLock { $0.object(forKey: Self.key(path, changed, side) as NSString) }
    }

    /// `side`: the longer one, in pixels. nil when the file has no picture or can't be read.
    func picture(of path: String, changed: Int64 = 0, side: CGFloat) async -> UIImage? {
        let key = Self.key(path, changed, side)
        if let image = memory.withLock({ $0.object(forKey: key as NSString) }) { return image }
        if nothing.withLock({ $0.contains(key) }) { return nil }
        guard await gate.enter() else { return nil }
        defer { gate.leave() }
        if let image = memory.withLock({ $0.object(forKey: key as NSString) }) { return image }
        let place = folder.appendingPathComponent(key + ".jpg")
        let made = await Task.detached(priority: .utility) { () -> CGImage? in
            if let kept = Self.read(place) { return kept }
            guard let image = await Self.make(path, CGFloat(Self.bucket(side))) else { return nil }
            Self.write(image, to: place)
            return image
        }.value
        guard let made else {
            // A picture that didn't come because the user scrolled away isn't a missing one.
            if !Task.isCancelled { nothing.withLock { _ = $0.insert(key) } }
            return nil
        }
        let image = UIImage(cgImage: made)
        memory.withLock { $0.setObject(image, forKey: key as NSString, cost: made.width * made.height * 4) }
        return image
    }

    private static func read(_ place: URL) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(place as CFURL, nil) else { return nil }
        return CGImageSourceCreateImageAtIndex(source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
    }

    private static func write(_ image: CGImage, to place: URL) {
        // Written next to it first: a half-written picture must never be read.
        let part = place.appendingPathExtension("part")
        guard let to = CGImageDestinationCreateWithURL(part as CFURL, UTType.jpeg.identifier as CFString, 1, nil) else { return }
        CGImageDestinationAddImage(to, image, [kCGImageDestinationLossyCompressionQuality: 0.8] as CFDictionary)
        guard CGImageDestinationFinalize(to) else { return }
        try? FileManager.default.removeItem(at: place)
        try? FileManager.default.moveItem(at: part, to: place)
    }

    private static func make(_ path: String, _ side: CGFloat) async -> CGImage? {
        let url = URL(fileURLWithPath: path)
        switch FileKind(name: path) {
        case .picture: return photo(CGImageSourceCreateWithURL(url as CFURL, nil), side)
        case .video: return await frame(url, side)
        case .music: return await cover(url, side)
        default: return nil
        }
    }

    static func photo(_ source: CGImageSource?, _ side: CGFloat) -> CGImage? {
        guard let source else { return nil }
        let about = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let points = [kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight].compactMap { (about?[$0] as? NSNumber)?.doubleValue }.reduce(1, *)
        // A small file can say it has any number of points, and opening it would take all memory.
        guard points <= 250_000_000 else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: side,
        ] as CFDictionary)
    }

    /// A moment a little into the video: the very first one is often black.
    private static func frame(_ url: URL, _ side: CGFloat) async -> CGImage? {
        await Deadline.run(.seconds(10)) {
            let asset = AVURLAsset(url: url)
            guard try await asset.load(.isPlayable) else { throw CancellationError() }
            let secs = try await asset.load(.duration).seconds
            let maker = AVAssetImageGenerator(asset: asset)
            maker.appliesPreferredTrackTransform = true
            maker.maximumSize = CGSize(width: side, height: side)
            maker.requestedTimeToleranceBefore = CMTime(seconds: 5, preferredTimescale: 600)
            maker.requestedTimeToleranceAfter = CMTime(seconds: 5, preferredTimescale: 600)
            return try await maker.image(at: CMTime(seconds: secs.isFinite ? min(secs * 0.1, 20) : 1, preferredTimescale: 600)).image
        }
    }

    private static func cover(_ url: URL, _ side: CGFloat) async -> CGImage? {
        let data = await Deadline.run(.seconds(10)) { try await Tags.cover(AVURLAsset(url: url)) }
        guard let data = data ?? nil else { return nil }
        return photo(CGImageSourceCreateWithData(data as CFData, nil), side)
    }
}

/// What is written in a file about itself: a name, who made it, a cover.
nonisolated enum Tags {
    #if ISIM
    static func cover(_: AVURLAsset) async throws -> Data? { nil }
    static func names(_: AVURLAsset) async throws -> (title: String, by: String) { ("", "") }
    #else
    static func cover(_ asset: AVURLAsset) async throws -> Data? {
        for tag in try await asset.load(.commonMetadata) where tag.commonKey == .commonKeyArtwork {
            if let data = try await tag.load(.dataValue) { return data }
        }
        return nil
    }

    static func names(_ asset: AVURLAsset) async throws -> (title: String, by: String) {
        var out = (title: "", by: "")
        for tag in try await asset.load(.commonMetadata) {
            if tag.commonKey == .commonKeyTitle { out.title = (try? await tag.load(.stringValue)) ?? "" }
            if tag.commonKey == .commonKeyArtist { out.by = (try? await tag.load(.stringValue)) ?? "" }
        }
        return out
    }
    #endif
}

/// Lets only a few in at once; the last to come is first, because that row is on the screen now.
nonisolated final class Gate: Sendable {
    private struct Waiting {
        var free: Int
        var queue: [(id: UUID, go: CheckedContinuation<Bool, Never>)] = []
    }

    private let state: Locked<Waiting>

    init(_ most: Int) { state = Locked(Waiting(free: most)) }

    /// False when the task was cancelled while it waited; then `leave` isn't called.
    func enter() async -> Bool {
        let id = UUID()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { (c: CheckedContinuation<Bool, Never>) in
                let now: Bool? = state.withLock { s in
                    if Task.isCancelled { return false }
                    if s.free > 0 {
                        s.free -= 1
                        return true
                    }
                    s.queue.append((id, c))
                    return nil
                }
                if let now { c.resume(returning: now) }
            }
        } onCancel: {
            let gone = state.withLock { s -> CheckedContinuation<Bool, Never>? in
                guard let n = s.queue.firstIndex(where: { $0.id == id }) else { return nil }
                return s.queue.remove(at: n).go
            }
            gone?.resume(returning: false)
        }
    }

    func leave() {
        let next = state.withLock { s -> CheckedContinuation<Bool, Never>? in
            if let last = s.queue.popLast() { return last.go }
            s.free += 1
            return nil
        }
        next?.resume(returning: true)
    }
}

/// The picture of a file with its length, or the icon of its type.
struct FileThumb: View {
    let file: LibraryFile
    /// nil = as wide as there is room.
    var width: CGFloat?
    var height: CGFloat
    var radius: CGFloat = 18

    @Environment(\.theme) private var theme
    @Environment(\.displayScale) private var scale
    @State private var image: UIImage?

    var body: some View {
        let color = theme.type(file.tint)
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let picture = image ?? known
        color.opacity(0.15)
            .overlay {
                if let picture {
                    Image(uiImage: picture).resizable().scaledToFill().transition(.opacity)
                } else {
                    Icon(file.icon, size: min(34, height * 0.5), grows: false).foregroundStyle(color)
                }
            }
            .frame(width: width, height: height)
            .frame(maxWidth: width == nil ? .infinity : nil)
            .clipShape(shape)
            .overlay(shape.strokeBorder(picture == nil ? color.opacity(0.3) : theme.border, lineWidth: 1))
            .overlay(alignment: .bottomTrailing) {
                if let secs = file.duration, height >= 60 {
                    Text(Format.clock(secs)).type(.tiny, digits: true, most: 1.2).dynamicTypeSize(...DynamicTypeSize.xLarge).foregroundStyle(.white)
                        .padding(.horizontal, 6).padding(.vertical, 3)
                        .background(.black.opacity(0.78), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .padding(6)
                }
            }
            .accessibilityHidden(true)
            .task(id: "\(file.path)|\(file.changedAt)") { await load() }
    }

    private var side: CGFloat { max(width ?? 200, height) * scale }

    private var known: UIImage? {
        file.thumbnail.flatMap { Pictures.shared.known($0, side: side) } ?? Previews.shared.known(file.path, changed: file.changedAt, side: side)
    }

    private func load() async {
        image = nil
        guard file.kind.hasPreview, known == nil else { return }
        // The picture the web has for a video is nicer than any moment of it; without a connection
        // the file has to do.
        var made: UIImage?
        if let web = file.thumbnail { made = await Pictures.shared.load(web, side: side) }
        if made == nil, !Task.isCancelled { made = await Previews.shared.picture(of: file.path, changed: file.changedAt, side: side) }
        if !Task.isCancelled, let made { withAnimation(.easeOut(duration: 0.15)) { image = made } }
    }
}
