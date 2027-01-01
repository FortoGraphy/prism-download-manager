import MediaPlayer
import PrismCore
import PrismShared
import UIKit

/// The lock screen, Control Centre, headphones and the car: what is playing and its buttons.
final class NowPlaying {
    private weak var player: Player?
    private var targets: [(MPRemoteCommand, Any)] = []
    private var cover: (source: String, picture: MPMediaItemArtwork?)?
    private var reading: Task<Void, Never>?

    init(_ player: Player) { self.player = player }

    func start() {
        guard targets.isEmpty else { return }
        let c = MPRemoteCommandCenter.shared()
        func on(_ command: MPRemoteCommand, _ run: @escaping @MainActor @Sendable (Player, Double) -> Void) {
            command.isEnabled = true
            targets.append((command, Self.listen(command) { [weak player] value in
                if let player, player.media != nil { run(player, value) }
            }))
        }
        on(c.playCommand) { p, _ in p.play() }
        on(c.pauseCommand) { p, _ in p.pause() }
        on(c.togglePlayPauseCommand) { p, _ in p.toggle() }
        on(c.nextTrackCommand) { p, _ in p.next() }
        on(c.previousTrackCommand) { p, _ in p.previous() }
        on(c.skipForwardCommand) { p, _ in p.skip(p.step) }
        on(c.skipBackwardCommand) { p, _ in p.skip(-p.step) }
        on(c.changePlaybackPositionCommand) { p, at in p.seek(to: at) }
        on(c.changePlaybackRateCommand) { p, rate in p.set(speed: rate) }
        c.changePlaybackRateCommand.supportedPlaybackRates = [0.5, 0.75, 1, 1.25, 1.5, 2]
    }

    func stop() {
        for (command, target) in targets {
            command.removeTarget(target)
            command.isEnabled = false
        }
        targets = []
        reading?.cancel()
        cover = nil
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        MPNowPlayingInfoCenter.default().playbackState = .stopped
    }

    /// Only when something changes; between that the system counts the time by itself.
    func update() {
        guard let player, let media = player.media, player.state != .empty else { return }
        let c = MPRemoteCommandCenter.shared()
        // The lock screen has room for one pair: songs change, videos jump.
        let changes = media.music && player.queue.count > 1
        c.nextTrackCommand.isEnabled = player.hasNext
        c.previousTrackCommand.isEnabled = changes
        c.skipForwardCommand.isEnabled = !changes
        c.skipBackwardCommand.isEnabled = !changes
        c.skipForwardCommand.preferredIntervals = [NSNumber(value: player.step)]
        c.skipBackwardCommand.preferredIntervals = [NSNumber(value: player.step)]
        c.changePlaybackPositionCommand.isEnabled = player.canSeek && !player.live

        var info: [String: Any] = [
            MPMediaItemPropertyTitle: media.title,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: player.clock.time,
            MPNowPlayingInfoPropertyPlaybackRate: player.state == .playing ? player.speed : 0,
            MPNowPlayingInfoPropertyDefaultPlaybackRate: player.speed,
            MPNowPlayingInfoPropertyMediaType: (media.music ? MPNowPlayingInfoMediaType.audio : .video).rawValue,
            MPNowPlayingInfoPropertyIsLiveStream: player.live,
        ]
        if player.clock.length > 0, !player.live { info[MPMediaItemPropertyPlaybackDuration] = player.clock.length }
        if let detail = media.detail { info[MPMediaItemPropertyArtist] = detail }
        if let picture = cover?.picture, cover?.source == media.picture { info[MPMediaItemPropertyArtwork] = picture }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
        MPNowPlayingInfoCenter.default().playbackState = player.isOn ? .playing : .paused
        read(media)
    }

    private func read(_ media: PlayerMedia) {
        guard let source = media.picture ?? media.path, cover?.source != source else { return }
        cover = (source, nil)
        reading?.cancel()
        reading = Task { [weak self] in
            let image = media.picture != nil ? await Pictures.shared.load(source, side: 600) : await Previews.shared.picture(of: source, side: 600)
            guard let self, !Task.isCancelled, let image, cover?.source == source else { return }
            cover?.picture = Self.artwork(image)
            update()
        }
    }

    /// Headphones, the car and the lock screen press the buttons on whatever thread they come.
    private nonisolated static func listen(_ command: MPRemoteCommand, _ run: @escaping @MainActor @Sendable (Double) -> Void) -> Any {
        command.addTarget { event in
            // A place in the video or a speed, when the command has one.
            let value = (event as? MPChangePlaybackPositionCommandEvent)?.positionTime ?? (event as? MPChangePlaybackRateCommandEvent).map { Double($0.playbackRate) } ?? 0
            OnMain.run { run(value) }
            return .success
        }
    }

    /// The system asks for the picture on a thread of its own.
    private nonisolated static func artwork(_ image: UIImage) -> MPMediaItemArtwork { MPMediaItemArtwork(boundsSize: image.size) { _ in image } }
}

extension Player {
    /// Seconds of one jump.
    var step: Double { Double(store.settings?.mobile.player.skipSecs ?? 10) }
}
