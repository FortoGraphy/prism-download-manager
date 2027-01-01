@preconcurrency import AVFoundation
import AVKit
import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The picture of the player. There is only one, and it goes from place to place (`SurfaceView`), so a
/// rotation, the mini player or picture in picture never start the video again.
final class PlayerSurface: UIView {
    /// Another one only when this one showed nothing (`renew`).
    private(set) var pictures = AVPlayerLayer()
    /// Where it can be, in the order in which the places came to the screen.
    private var places: [Place] = []

    private struct Place { weak var holder: SurfaceView.Holder? }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = .clear
        pictures.videoGravity = .resizeAspect
        layer.addSublayer(pictures)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { nil }

    func show(_ player: AVPlayer) {
        if pictures.player !== player { pictures.player = player }
    }

    /// The player given to the layer once more, which then asks for its picture again.
    func giveAgain(_ player: AVPlayer) {
        pictures.player = nil
        pictures.player = player
    }

    /// A new layer in the place of one that shows nothing.
    func renew(_ player: AVPlayer) {
        let old = pictures
        old.player = nil
        pictures = AVPlayerLayer()
        pictures.videoGravity = old.videoGravity
        pictures.frame = bounds
        layer.insertSublayer(pictures, above: old)
        old.removeFromSuperlayer()
        pictures.player = player
    }

    /// Fills the window and cuts the edges, or shows everything.
    var fills = false {
        didSet { if fills != oldValue { pictures.videoGravity = fills ? .resizeAspectFill : .resizeAspect } }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard pictures.frame != bounds else { return }
        // The layer would grow on its own a moment later than the rest.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        pictures.frame = bounds
        CATransaction.commit()
    }

    // ----- where it is

    fileprivate func came(_ holder: SurfaceView.Holder) {
        places.removeAll { $0.holder == nil || $0.holder === holder }
        places.append(Place(holder: holder))
        settle()
    }

    fileprivate func left(_ holder: SurfaceView.Holder) {
        places.removeAll { $0.holder == nil || $0.holder === holder }
        // The old place is just being taken apart.
        DispatchQueue.main.async { [weak self] in self?.settle() }
    }

    /// Into the place where it belongs: a page before the small player, and of two pages the one that came
    /// later. A page that is only sliding away can't take it back, and when it is gone, the one under it
    /// has the picture again.
    func settle() {
        var best: SurfaceView.Holder?
        for case let h? in places.map(\.holder) where h.window != nil && h.rank >= best?.rank ?? 0 { best = h }
        guard let best else { return }
        fills = best.fills
        guard superview !== best else { return }
        best.addSubview(self)
        best.setNeedsLayout()
    }
}

/// A place in SwiftUI where the picture can be (`PlayerSurface.settle`).
struct SurfaceView: UIViewRepresentable {
    let player: Player
    var fills = false
    /// The small player: it has the picture only when no page has it.
    var small = false

    func makeUIView(context _: Context) -> Holder { Holder(player.surface, rank: small ? 0 : 1, fills: fills) }
    func updateUIView(_ view: Holder, context _: Context) { view.fills = fills }

    final class Holder: UIView {
        private weak var surface: PlayerSurface?
        let rank: Int
        var fills: Bool { didSet { if fills != oldValue, surface?.superview === self { surface?.fills = fills } } }

        init(_ surface: PlayerSurface, rank: Int, fills: Bool) {
            self.surface = surface
            self.rank = rank
            self.fills = fills
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder _: NSCoder) { nil }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window != nil { surface?.came(self) } else { surface?.left(self) }
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            guard let surface, surface.superview === self, surface.frame != bounds else { return }
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            surface.frame = bounds
            CATransaction.commit()
        }
    }
}

/// Whether a film that runs is really seen. The system says it once, when the first picture is there; if
/// that word is lost, or the layer has nothing to show, the film would only be heard until it is opened
/// again. So while it runs, it is looked at, and a layer that stays empty is helped.
struct PictureWatch {
    enum Step: Equatable {
        case wait
        /// The picture is there.
        case seen
        /// Still nothing: the first help, the second one…
        case help(Int)
    }

    private var since: Date?
    private var helps = 0
    /// So long it may take by itself, and then after every help.
    static let patience = 0.8
    /// Then it is up to the system; more would only flicker.
    static let most = 4

    /// `runs`: its time goes on, it has a picture, and there is a place on the screen for it.
    mutating func look(runs: Bool, ready: Bool, now: Date = Date()) -> Step {
        if ready { since = nil; return .seen }
        guard runs, helps < Self.most else { since = nil; return .wait }
        guard let since else { since = now; return .wait }
        guard now.timeIntervalSince(since) >= Self.patience else { return .wait }
        helps += 1
        self.since = now
        return .help(helps)
    }
}

/// The small window over other apps.
final class PictureInPicture: NSObject, AVPictureInPictureControllerDelegate {
    private weak var player: Player?
    private var controller: AVPictureInPictureController?

    init(_ player: Player) { self.player = player }

    var possible: Bool { AVPictureInPictureController.isPictureInPictureSupported() }

    /// Made when it is first needed: the system prepares a lot with it.
    private func make() -> AVPictureInPictureController? {
        if let controller { return controller }
        guard possible, let player else { return nil }
        controller = AVPictureInPictureController(playerLayer: player.surface.pictures)
        controller?.delegate = self
        return controller
    }

    /// Leaving Prism with a video starts it.
    var automatic = false {
        didSet {
            guard automatic != oldValue || controller == nil && automatic else { return }
            if automatic { make()?.canStartPictureInPictureAutomaticallyFromInline = true } else { controller?.canStartPictureInPictureAutomaticallyFromInline = false }
        }
    }

    func toggle() {
        guard let c = make() else { return }
        if c.isPictureInPictureActive { c.stopPictureInPicture() } else { c.startPictureInPicture() }
    }

    /// It belonged to a player that is no more.
    func forget() {
        controller?.delegate = nil
        controller = nil
        player?.float(false)
    }

    func stop() { if controller?.isPictureInPictureActive == true { controller?.stopPictureInPicture() } }

    nonisolated func pictureInPictureControllerDidStartPictureInPicture(_: AVPictureInPictureController) {
        OnMain.run { self.player?.float(true) }
    }

    nonisolated func pictureInPictureControllerDidStopPictureInPicture(_: AVPictureInPictureController) {
        OnMain.run { self.player?.float(false) }
    }

    nonisolated func pictureInPictureController(_: AVPictureInPictureController, failedToStartPictureInPictureWithError _: any Error) {
        OnMain.run { self.player?.float(false) }
    }

    /// Back into Prism: to the page of the video, wherever the app is now.
    nonisolated func pictureInPictureController(
        _: AVPictureInPictureController, restoreUserInterfaceForPictureInPictureStopWithCompletionHandler done: @escaping (Bool) -> Void
    ) {
        nonisolated(unsafe) let done = done
        OnMain.run {
            guard let player = self.player, player.media != nil else { return done(false) }
            if player.pages == 0 { player.show() }
            // The page needs a moment to be there; the small window flies into it.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { done(true) }
        }
    }
}

/// Subtitles inside a file: the system reads them, Prism draws them like all others.
final class LegibleWords: NSObject, AVPlayerItemLegibleOutputPushDelegate {
    private weak var item: AVPlayerItem?
    private let output = AVPlayerItemLegibleOutput()
    private let say: (String?) -> Void

    init(_ item: AVPlayerItem, option: Int, say: @escaping (String?) -> Void) {
        self.item = item
        self.say = say
        super.init()
        output.suppressesPlayerRendering = true
        output.setDelegate(self, queue: .main)
        item.add(output)
        Task { @MainActor [weak item] in
            guard let item, let group = await item.group(.legible), group.options.indices.contains(option) else { return }
            item.select(group.options[option], in: group)
        }
    }

    func stop() {
        guard let item else { return }
        item.remove(output)
        Task { @MainActor in
            if let group = await item.group(.legible) { item.select(nil, in: group) }
        }
    }

    nonisolated func legibleOutput(_: AVPlayerItemLegibleOutput, didOutputAttributedStrings strings: [NSAttributedString], nativeSampleBuffers _: [Any], forItemTime _: CMTime) {
        let text = strings.map(\.string).joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
        OnMain.run { self.say(text.isEmpty ? nil : text) }
    }
}

extension AVPlayerItem {
    /// The sounds or the captions to choose from. A file is read away from the main thread; the
    /// system's asset may be used from any, it only doesn't say so.
    func group(_ kind: AVMediaCharacteristic) async -> AVMediaSelectionGroup? {
        nonisolated(unsafe) let asset = asset
        return try? await asset.loadMediaSelectionGroup(for: kind)
    }
}
