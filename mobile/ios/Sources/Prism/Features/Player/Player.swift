import AVFoundation
import Foundation
import PrismCore
import PrismShared
import SwiftUI
import UIKit
import VideoToolbox

/// The one player of the app: downloaded files and Prism Tube. Views only show it and tell it
/// what to do, so it goes on through rotations, other screens and the background.
/// How to use it: README.md in this folder.
@Observable
final class Player {
    static let shared = Player()

    enum State: Equatable {
        /// Nothing is open.
        case empty
        /// Finding out what to play and loading its beginning.
        case opening
        case playing
        case paused
        /// It should play, but the connection is behind.
        case waiting
        case ended
        case failed(PlayerTrouble)
    }

    // ----- what is playing

    private(set) var state = State.empty
    private(set) var queue: [PlayerMedia] = []
    private(set) var place = 0
    var media: PlayerMedia? { queue.indices.contains(place) ? queue[place] : nil }
    let clock = PlayerClock()
    /// The streams of what is playing, when it is online.
    private(set) var playback: Playback?
    /// Its own stream can be watched live.
    private(set) var live = false
    /// The shape of the picture; nil before it is known, and for music.
    private(set) var shape: CGSize?
    /// The first picture is there; until then the poster is shown.
    private(set) var seen = false

    // ----- how

    private(set) var speed = 1.0
    /// The finger holds the picture: faster until it is lifted.
    private(set) var held = false
    private(set) var muted = false
    /// The user's choice from `playback.qualities`; nil = by itself.
    private(set) var quality: Int?
    private(set) var sounds: [String] = []
    private(set) var sound = 0
    private(set) var caption = CaptionChoice.off
    /// Subtitle files next to the video, and those the user added.
    private(set) var subtitleFiles: [SubtitleFile] = []
    /// Subtitles inside the file, by name.
    private(set) var insideCaptions: [String] = []
    /// What is said now.
    private(set) var line: String?
    private(set) var sleep: SleepTimer?
    enum Again { case off, all, one }
    /// What happens when the list, or what is playing, is over.
    private(set) var again = Again.off
    private(set) var shuffled = false
    /// What was just jumped over by itself.
    private(set) var skipped: PlayerMedia.Skip?

    // ----- where it is shown

    /// The picture fills the window.
    var full = false
    /// Touches do nothing until it is unlocked.
    var locked = false
    /// How many pages with the player are on the screen; the mini player is there when none is.
    private(set) var pages = 0
    private(set) var floating = false
    var canFloat: Bool { hasPicture && pip.possible }
    /// Opens the page of what is playing: from the mini player and from picture in picture.
    @ObservationIgnored var expand: (PlayerMedia) -> Void = { _ in }

    var hasPicture: Bool { !(media?.music ?? true) }
    var isOn: Bool { state == .playing || state == .waiting || state == .opening && wanted }
    var hasNext: Bool { place + 1 < queue.count }
    var hasPrevious: Bool { place > 0 }
    var canSeek: Bool { clock.length > 0 }

    // ----- inside

    /// Another one only after the system's media service has crashed (`rebuild`).
    @ObservationIgnored private(set) var av = AVPlayer()
    @ObservationIgnored let surface = PlayerSurface()
    @ObservationIgnored private(set) lazy var pip = PictureInPicture(self)
    @ObservationIgnored private lazy var nowPlaying = NowPlaying(self)
    @ObservationIgnored private let positions: Positions
    @ObservationIgnored var store: PrismStore { given ?? AppModel.shared.store }
    @ObservationIgnored private let given: PrismStore?
    @ObservationIgnored var notices: Notices { AppModel.shared.notices }

    /// The user wants it to play. What the player does right now can differ: calls, the network.
    @ObservationIgnored private(set) var wanted = false
    /// Every load has its number; the answer to an older one is thrown away.
    @ObservationIgnored private var turn = 0
    @ObservationIgnored private var loading: Task<Void, Never>?
    @ObservationIgnored private var open: StreamAsset?
    @ObservationIgnored private var marks: [NSKeyValueObservation] = []
    @ObservationIgnored private var itemMarks: [NSKeyValueObservation] = []
    @ObservationIgnored private var ready: NSKeyValueObservation?
    @ObservationIgnored private var listening: [any NSObjectProtocol] = []
    @ObservationIgnored private var ticking: Any?
    @ObservationIgnored private var begin: Double?
    @ObservationIgnored private var seeking = false
    @ObservationIgnored private var nextSeek: (time: Double, exact: Bool)?
    @ObservationIgnored private var cues: CueList?
    @ObservationIgnored private var captionTask: Task<Void, Never>?
    @ObservationIgnored private var words: LegibleWords?
    @ObservationIgnored private var fileKey: String?
    @ObservationIgnored private var told = Date.distantPast
    /// The stream was asked for again and has not played long enough since to try once more.
    @ObservationIgnored private var renewed: Date?
    @ObservationIgnored private var link: Reach?
    @ObservationIgnored private var linkChanged = false
    @ObservationIgnored private var stalled: Date?
    @ObservationIgnored private var ahead: (id: String, task: Task<Playback, any Error>)?
    @ObservationIgnored private var continues = true
    /// The list as it came, while it is shuffled.
    @ObservationIgnored private var ordered: [PlayerMedia] = []
    @ObservationIgnored private var interrupted = false
    @ObservationIgnored private var sleepTask: Task<Void, Never>?
    @ObservationIgnored private var skipTask: Task<Void, Never>?
    @ObservationIgnored private var volume: Float = 1
    @ObservationIgnored private var watch = PictureWatch()

    init(store: PrismStore? = nil, positions: Positions = .shared) {
        given = store
        self.positions = positions
        surface.show(av)
    }

    /// What this device plays smoothly, for `Core.tubePlay`.
    static let caps: PlayerCaps = {
        let screen = UIScreen.main.nativeBounds.size
        return PlayerCaps(
            h264: 2160, hevc: VTIsHardwareDecodeSupported(kCMVideoCodecType_HEVC) ? 2160 : 0, vp9: 0,
            av1: VTIsHardwareDecodeSupported(kCMVideoCodecType_AV1) ? 2160 : 0, opus: false,
            hdr: AVPlayer.eligibleForHDRPlayback, screen: UInt32(max(360, min(screen.width, screen.height)))
        )
    }()

    // ----- open and close

    /// Plays a list from one of its places. `continues`: after one ends, the next one starts.
    func open(_ list: [PlayerMedia], at first: Int = 0, continues: Bool = true) {
        guard list.indices.contains(first) else { return }
        LastRun.step("player: opens \(list[first].isFile ? "a file" : "a stream")\(list[first].music ? ", music" : "")")
        leave()
        drop(ahead: list[first].id)
        connect()
        queue = list
        place = first
        self.continues = continues
        wanted = true
        locked = false
        quality = nil
        captionTouched = false
        spared = nil
        ordered = []
        if shuffled { shuffle() }
        load(from: list[first].start)
    }

    func open(_ media: PlayerMedia) { open([media]) }

    /// More to play after what is there.
    func append(_ media: PlayerMedia) { queue.append(media) }

    /// Right after what plays now, also when it is in the queue already.
    func next(_ media: PlayerMedia) {
        guard let now = self.media, let list = Self.placed(media, after: now.id, in: queue) else { return }
        replace(queue: list)
    }

    /// One that is there already is moved, not added again. nil: it is the one that plays.
    nonisolated static func placed<M: Identifiable>(_ new: M, after now: M.ID, in list: [M]) -> [M]? {
        var rest = list.filter { $0.id != new.id }
        guard new.id != now, let at = rest.firstIndex(where: { $0.id == now }) else { return nil }
        rest.insert(list.first { $0.id == new.id } ?? new, at: at + 1)
        return rest
    }

    /// Another list behind what is playing, without touching it: the order changed, or the rest of
    /// a playlist came. What plays must be in it.
    func replace(queue list: [PlayerMedia]) {
        guard let media, let at = list.firstIndex(where: { $0.id == media.id }) else { return }
        queue = list
        place = at
        nowPlaying.update()
    }

    /// Chapters and parts to skip often come later than the video.
    func mark(_ id: String, chapters: [PlayerMedia.Chapter], skips: [PlayerMedia.Skip]) {
        for i in queue.indices where queue[i].id == id {
            queue[i].chapters = chapters
            queue[i].skips = skips
        }
    }

    /// Stops and forgets everything. The sound goes back to other apps.
    func close() {
        guard state != .empty else { return }
        LastRun.step("player: closes")
        leave()
        turn += 1
        loading?.cancel()
        drop(ahead: nil)
        pip.stop()
        unload()
        queue = []
        ordered = []
        place = 0
        again = .off
        shuffled = false
        wanted = false
        state = .empty
        full = false
        locked = false
        speed = 1
        sleepOff()
        quality = nil
        if let ticking { av.removeTimeObserver(ticking) }
        ticking = nil
        marks = []
        ready = nil
        waiting?.cancel()
        waiting = nil
        for l in listening { NotificationCenter.default.removeObserver(l) }
        listening = []
        nowPlaying.stop()
        AudioSession.free()
    }

    /// The last word about what was playing before something else takes its place.
    private func leave() {
        guard let media, state != .empty else { return }
        if clock.length > 0 || clock.time > 0 { tell(media) }
    }

    private func unload() {
        itemMarks = []
        captionTask?.cancel()
        words = nil
        cues = nil
        av.replaceCurrentItem(with: nil)
        open?.relay?.stop()
        open = nil
        playback = nil
        live = false
        shape = nil
        seen = false
        watch = PictureWatch()
        sounds = []
        sound = 0
        caption = .off
        subtitleFiles = []
        insideCaptions = []
        line = nil
        clock.time = 0
        clock.length = 0
        clock.loaded = 0
        clock.dragged = nil
        begin = nil
        seeking = false
        nextSeek = nil
        stalled = nil
        fileKey = nil
    }

    // ----- loading

    private func load(from start: Double?, fresh: Bool = false) {
        guard let media else { return }
        turn += 1
        let turn = turn
        loading?.cancel()
        let kept = fresh ? (caption, clock.time, clock.length) : nil
        unload()
        if let kept { (caption, clock.time, clock.length) = kept }
        if !fresh { renewed = nil }
        linkChanged = false
        state = .opening
        nowPlaying.update()
        // The first time of a run the sound of the phone is set up for a film. Early, so that it doesn't
        // change under one that has just begun.
        AudioSession.take(video: hasPicture)
        loading = Task { [weak self] in
            do {
                switch media.source {
                case .file(let path): try await self?.load(file: path, media, from: start, turn: turn)
                case .stream(let ask):
                    guard let p = try await self?.streams(media.id, ask, fresh: fresh) else { return }
                    try await self?.load(streams: p, from: start, turn: turn)
                }
            } catch {
                guard let self, self.turn == turn, var p = Problem(error) else { return }
                // Its page in the browser offers Prism Tube again: that would send one round in a circle.
                if media.path == nil, p.text.key.hasPrefix("Prism couldn't read the video") {
                    p = Problem(tk("The video couldn't be played."), detail: p.detail ?? p.text.key, fix: .retry)
                }
                fail(PlayerTrouble(problem: p))
            }
        }
    }

    /// The streams of a video: those already asked for, or a new question. One at a time.
    private func streams(_ id: String, _ ask: @escaping (Bool) async throws -> Playback, fresh: Bool) async throws -> Playback {
        if let ahead {
            self.ahead = nil
            if ahead.id == id, !fresh {
                let task = ahead.task
                let p = try? await withTaskCancellationHandler { try await task.value } onCancel: { task.cancel() }
                try Task.checkCancellation()
                if let p, !Self.old(p) { return p }
            } else {
                ahead.task.cancel()
                _ = try? await ahead.task.value
                try Task.checkCancellation()
            }
        }
        return try await ask(fresh)
    }

    private static func old(_ p: Playback) -> Bool {
        p.expiresAt.map { Double($0) / 1000 < Date().timeIntervalSince1970 + 60 } ?? false
    }

    /// The next video's streams, shortly before they are needed.
    private func lookAhead() {
        guard ahead == nil, continues, hasNext, case .stream(let ask) = queue[place + 1].source else { return }
        ahead = (queue[place + 1].id, Task { try await ask(false) })
    }

    private func drop(ahead id: String?) {
        guard let ahead, ahead.id != id else { return }
        ahead.task.cancel()
        self.ahead = nil
    }

    private func load(streams p: Playback, from start: Double?, turn: Int) async throws {
        LastRun.step("player: has the streams\(p.live ? ", live" : "")\(p.proxy == nil ? "" : ", through a proxy")")
        let made = try await StreamAsset.make(p, quality: quality, core: store.core)
        guard self.turn == turn, !Task.isCancelled else {
            made.relay?.stop()
            return
        }
        open = made
        // Reading the page took its own time; the wait for the first picture begins only now.
        openedAt = Date()
        playback = p
        live = p.live
        if !p.live, let secs = p.duration { clock.length = secs }
        install(item(of: made, p), from: start ?? p.start.map(Double.init))
        if caption == .off, let n = p.caption { choose(caption: .online(Int(n))) } else if caption != .off { choose(caption: caption) }
    }

    private func item(of made: StreamAsset, _ p: Playback) -> AVPlayerItem {
        let item = AVPlayerItem(asset: made.asset)
        // The player's own choice goes up to the quality from the settings, not over it.
        let n = Int(p.preferred)
        if made.adapts, p.qualities.indices.contains(n), let w = p.qualities[n].width, let h = p.qualities[n].height {
            #if !ISIM
            item.preferredMaximumResolution = CGSize(width: Int(w), height: Int(h))
            #endif
        }
        // The system can't send these addresses to a TV: they are answered by this app.
        av.allowsExternalPlayback = made.loader == nil && made.relay == nil
        return item
    }

    private func load(file path: String, _ media: PlayerMedia, from start: Double?, turn: Int) async throws {
        let found = await Task.detached(priority: .userInitiated) { () -> UInt64? in
            guard let a = try? FileManager.default.attributesOfItem(atPath: path) else { return nil }
            return (a[.size] as? NSNumber)?.uint64Value ?? 0
        }.value
        guard self.turn == turn else { return }
        guard let size = found else { throw Problem(tk("The file is no longer there.")) }
        let asset = AVURLAsset(url: URL(fileURLWithPath: path))
        // A damaged file can keep the system busy for ever.
        let plays = await Deadline.run(.seconds(15)) { try await asset.load(.isPlayable) } ?? false
        guard self.turn == turn, !Task.isCancelled else { return }
        guard plays else { return fail(Self.unplayable(path)) }
        av.allowsExternalPlayback = true
        let key = Positions.key(path, size: size)
        fileKey = key
        let remembers = store.settings?.mobile.player.remember ?? true
        install(AVPlayerItem(asset: asset), from: start ?? (remembers ? positions.mark(key)?.at : nil))
        if media.music { readTags(asset, turn: turn) } else { findSubtitles(path, turn: turn) }
    }

    /// The name of a song and who sings it stand in the file.
    private func readTags(_ asset: AVURLAsset, turn: Int) {
        Task { [weak self] in
            let found = await Deadline.run(.seconds(8)) { try await Tags.names(asset) }
            guard let self, self.turn == turn, let found, queue.indices.contains(place) else { return }
            if !found.title.isEmpty { queue[place].title = found.title }
            if !found.by.isEmpty { queue[place].detail = found.by }
            nowPlaying.update()
        }
    }

    /// What the system can't open the core can turn into something it can.
    static func unplayable(_ path: String) -> PlayerTrouble {
        let ext = (path as NSString).pathExtension.lowercased()
        let sound = ["ogg", "oga", "opus", "wma", "ape", "wv"].contains(ext)
        let known = ["mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "mts", "m2ts", "ogv", "vob", "f4v", "divx"].contains(ext) || sound
        guard known else {
            return PlayerTrouble(problem: Problem(tk("This file can't be played here. It is damaged, or this device doesn't know its format.")), convert: "mp4")
        }
        let text = CoreText(key: tk("iPhone and iPad can't play {format} files. Prism can convert it, or another app may open it."), args: ["format": ext.uppercased()], count: nil)
        return PlayerTrouble(problem: Problem(text: text), convert: sound ? "m4a" : "mp4")
    }

    private func install(_ item: AVPlayerItem, from start: Double?) {
        #if !ISIM
        item.audioTimePitchAlgorithm = .timeDomain
        #endif
        begin = start.flatMap { $0 > 1 ? $0 : nil }
        if let begin { clock.time = begin }
        itemMarks = [
            follow(item, \.status) { [weak self, weak item] in self?.changed(item) },
            follow(item, \.presentationSize) { [weak self, weak item] in
                guard let self, let item, item == av.currentItem, item.presentationSize.width > 0 else { return }
                if shape != item.presentationSize { shape = item.presentationSize }
            },
        ]
        LastRun.step("player: gives it to the system")
        AudioSession.take(video: hasPicture)
        applyBackground()
        av.replaceCurrentItem(with: item)
    }

    private func changed(_ item: AVPlayerItem?) {
        guard let item, item == av.currentItem else { return }
        switch item.status {
        case .readyToPlay:
            let secs = item.duration.seconds
            if secs.isFinite, secs > 0 { clock.length = secs } else if !live, playback?.duration == nil { live = playback != nil }
            findTracks(item)
            if let begin {
                self.begin = nil
                seek(to: min(begin, max(0, clock.length > 0 ? clock.length - 1 : begin)))
            }
            if wanted { play() } else { settle() }
        case .failed: broken(item.error)
        default: break
        }
    }

    // ----- when it doesn't work

    private func fail(_ trouble: PlayerTrouble) {
        LastRun.step("player: failed")
        state = .failed(trouble)
        media?.heard(.failed(trouble.problem))
        nowPlaying.update()
        AudioSession.free()
    }

    /// The item is dead. Online addresses are asked for once more by itself.
    private func broken(_ error: (any Error)?) {
        guard let media else { return }
        if let path = media.path {
            var trouble = Self.unplayable(path)
            trouble.problem.detail = error.map { String(describing: $0) }
            return fail(trouble)
        }
        if renew() { return }
        var problem = open?.loader?.trouble.withLock { $0 } ?? Problem(tk("The video stopped loading. Check the connection and try again."), fix: .retry)
        if problem.detail == nil { problem.detail = error.map { ($0 as NSError).domain + " \(($0 as NSError).code)" } }
        fail(PlayerTrouble(problem: problem))
    }

    /// Asks for new addresses and goes on where it was. False when that was just done.
    private func renew() -> Bool {
        guard media?.path == nil, state != .empty else { return false }
        if let renewed, Date().timeIntervalSince(renewed) < 120 { return false }
        let at = begin ?? clock.time
        load(from: live ? nil : at, fresh: true)
        renewed = Date()
        return true
    }

    /// "Try again" after an error.
    func retry() {
        guard media != nil else { return }
        let at = clock.time
        wanted = true
        let online = media?.path == nil
        load(from: at > 1 ? at : media?.start, fresh: online)
    }

    /// The core has made a file the system plays from this one.
    func converted(to path: String) {
        guard let media else { return }
        queue[place] = PlayerMedia(
            id: path, title: media.title, detail: media.detail, picture: media.picture, music: media.music, source: .file(path), start: nil, chapters: media.chapters,
            skips: media.skips, heard: media.heard
        )
        wanted = true
        load(from: nil)
    }

    // ----- play

    func play() {
        guard media != nil else { return }
        interrupted = false
        wanted = true
        if case .failed = state { return retry() }
        if state == .ended { seek(to: 0) }
        guard av.currentItem != nil else { return }
        // After a night of pause the addresses are too old.
        if let playback, Self.old(playback), renew() { return }
        AudioSession.take(video: hasPicture)
        let rate = Float(held ? holdSpeed : speed)
        av.defaultRate = rate
        av.rate = rate
        settle()
    }

    func pause() {
        wanted = false
        interrupted = false
        av.pause()
        settle()
        if let media, clock.length > 0 { tell(media) }
    }

    func toggle() { isOn ? pause() : play() }

    /// The state as the user should see it.
    private func settle() {
        guard state != .empty, av.currentItem != nil else { return }
        if case .failed = state { return }
        let new: State
        if !wanted {
            new = state == .ended ? .ended : .paused
        } else {
            switch av.timeControlStatus {
            case .playing: new = .playing
            case .waitingToPlayAtSpecifiedRate: new = seen || !hasPicture && clock.time > 0 ? .waiting : .opening
            default: new = av.currentItem?.status == .readyToPlay ? .waiting : .opening
            }
        }
        if new == .waiting, stalled == nil { stalled = Date() } else if new != .waiting { stalled = nil }
        if new != state {
            LastRun.step("player: \(new)")
            state = new
            nowPlaying.update()
        }
    }

    /// The system paused or started it by itself: headphones pulled out, picture in picture.
    private func followStatus() {
        if av.timeControlStatus == .paused, wanted, state == .playing || state == .waiting, !seeking, !interrupted, av.currentItem?.status == .readyToPlay {
            wanted = false
        } else if av.timeControlStatus == .playing, !wanted {
            wanted = true
        }
        settle()
    }

    // ----- move

    /// `exact`: to the very moment; dragging the slider takes the nearest picture, which is faster.
    func seek(to time: Double, exact: Bool = true) {
        // The system ends the app for a time that isn't one.
        guard time.isFinite else { return }
        let end = clock.length > 0 && clock.length.isFinite ? clock.length : 1e9
        let time = min(max(0, time), end)
        clock.time = time
        if state == .ended { state = .paused }
        guard av.currentItem?.status == .readyToPlay else {
            begin = time
            return
        }
        nextSeek = (time, exact)
        if !seeking { goSeek() }
    }

    /// One jump after another; those in between are left out.
    private func goSeek() {
        guard let (time, exact) = nextSeek, let item = av.currentItem else { return }
        nextSeek = nil
        seeking = true
        let near: CMTime = exact ? .zero : CMTime(seconds: 1.5, preferredTimescale: 600)
        let turn = turn
        av.seek(to: CMTime(seconds: time, preferredTimescale: 600), toleranceBefore: near, toleranceAfter: near) { _ in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { [weak self, weak item] in
                    guard let self, self.turn == turn, item == av.currentItem else { return }
                    seeking = false
                    if nextSeek != nil { return goSeek() }
                    showLine()
                    if wanted, av.timeControlStatus == .paused { play() }
                    nowPlaying.update()
                }
            }
        }
    }

    func skip(_ secs: Double) {
        guard canSeek || live else { return }
        seek(to: clock.time + secs)
        if let media, !wanted { tell(media) }
    }

    /// The finger is on the slider. The picture follows it, the sound waits.
    func drag(to fraction: Double) {
        guard clock.length > 0 else { return }
        let time = min(1, max(0, fraction)) * clock.length
        clock.dragged = time
        seek(to: time, exact: false)
    }

    func drop() {
        guard let time = clock.dragged else { return }
        clock.dragged = nil
        seek(to: time)
        if let media, !wanted { tell(media) }
    }

    /// To where a live stream is right now.
    func goLive() {
        guard live, let last = av.currentItem?.seekableTimeRanges.last?.timeRangeValue else { return }
        let end = CMTimeRangeGetEnd(last)
        if end.isNumeric { av.seek(to: end) }
        play()
    }

    func next() { go(to: place + 1) }

    /// Back to the beginning first, as everywhere.
    func previous() { if clock.time > 5 || !hasPrevious { seek(to: 0) } else { go(to: place - 1) } }

    func go(to index: Int) {
        guard queue.indices.contains(index) else { return }
        leave()
        drop(ahead: queue[index].id)
        place = index
        quality = nil
        captionTouched = false
        spared = nil
        wanted = true
        load(from: queue[index].start)
    }

    /// Off, the whole list, this one.
    func turnAgain() { again = again == .off ? .all : again == .all ? .one : .off }

    /// What plays stays; the others get another order, or their own back.
    func set(shuffled on: Bool) {
        guard on != shuffled, let media else { return }
        shuffled = on
        if on {
            shuffle()
        } else if !ordered.isEmpty {
            queue = ordered
            ordered = []
            place = queue.firstIndex { $0.id == media.id } ?? 0
        }
        nowPlaying.update()
    }

    private func shuffle() {
        guard let media, queue.count > 1 else { return }
        ordered = queue
        queue = [media] + queue.filter { $0.id != media.id }.shuffled()
        place = 0
    }

    /// Files were deleted or renamed: what plays from them stops, or goes on under the new name.
    func files(gone: Set<String>, renamed: [String: String] = [:]) {
        guard state != .empty else { return }
        if let media, let path = media.path, gone.contains(path) { return close() }
        let now = media?.id
        queue.removeAll { $0.path.map(gone.contains) ?? false }
        ordered.removeAll { $0.path.map(gone.contains) ?? false }
        place = queue.firstIndex { $0.id == now } ?? 0
        for i in queue.indices {
            guard let path = queue[i].path, let new = renamed[path] else { continue }
            let old = queue[i]
            queue[i] = PlayerMedia(
                id: new, title: Self.title(old.title, was: path, now: new), detail: old.detail, picture: old.picture, music: old.music, source: .file(new), start: old.start,
                chapters: old.chapters, skips: old.skips, heard: old.heard
            )
        }
    }

    /// What a file is called after it was moved or renamed. A video may be shown under its title; it is
    /// what the user called the file then, as in the lists.
    static func title(_ title: String, was old: String, now new: String) -> String {
        let (before, after) = ((old as NSString).lastPathComponent, (new as NSString).lastPathComponent)
        if before == after { return title }
        return title == before ? after : (after as NSString).deletingPathExtension
    }

    // ----- how it plays

    static let speeds = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4]

    func set(speed new: Double) {
        speed = min(4, max(0.25, new))
        applySpeed()
    }

    private var holdSpeed: Double { store.settings?.mobile.player.holdSpeed ?? 2 }

    /// The finger holds the picture. False when the setting is off.
    @discardableResult
    func hold(_ on: Bool) -> Bool {
        guard on != held else { return on }
        if on, holdSpeed <= 0 || state != .playing { return false }
        held = on
        applySpeed()
        return on
    }

    private func applySpeed() {
        let rate = Float(held ? holdSpeed : speed)
        av.defaultRate = rate
        if av.rate != 0 { av.rate = rate }
        nowPlaying.update()
    }

    func set(muted new: Bool) {
        muted = new
        av.isMuted = new
    }

    /// Goes on at the same moment in the other quality.
    func choose(quality new: Int?) {
        guard new != quality, playback != nil else { return }
        quality = new
        guard let p = playback else { return }
        let at = clock.time, kept = caption
        turn += 1
        let turn = turn
        loading?.cancel()
        let old = open
        state = .opening
        loading = Task { [weak self] in
            guard let self else { return }
            do {
                let made = try await StreamAsset.make(p, quality: quality, core: store.core)
                guard self.turn == turn, !Task.isCancelled else {
                    made.relay?.stop()
                    return
                }
                old?.relay?.stop()
                open = made
                seeking = false
                nextSeek = nil
                caption = kept
                install(item(of: made, p), from: live ? nil : at)
            } catch {
                guard self.turn == turn, let problem = Problem(error) else { return }
                fail(PlayerTrouble(problem: problem))
            }
        }
    }

    // ----- sounds and captions

    private func findTracks(_ item: AVPlayerItem) {
        let turn = turn
        Task { [weak self] in
            let audio = await item.group(.audible)
            let words = await item.group(.legible)
            guard let self, self.turn == turn, item == av.currentItem else { return }
            if let audio, audio.options.count > 1 {
                sounds = audio.options.enumerated().map { i, o in name(o, i) }
                if let on = item.currentMediaSelection.selectedMediaOption(in: audio), let n = audio.options.firstIndex(of: on) { sound = n }
            } else {
                sounds = []
            }
            if let words, media?.isFile == true, !words.options.isEmpty {
                insideCaptions = words.options.enumerated().map { i, o in name(o, i) }
                // The system would draw them its own way and choose by its own settings.
                item.select(nil, in: words)
            }
            chooseFirstCaption()
        }
    }

    private func name(_ o: AVMediaSelectionOption, _ n: Int) -> String {
        if let tag = o.extendedLanguageTag, tag != "und", let name = Language.shared.locale.localizedString(forIdentifier: tag) {
            return name.prefix(1).uppercased() + name.dropFirst()
        }
        return o.displayName.isEmpty || o.displayName == "Unknown language" ? t("Track {n}", ["n": n + 1]) : o.displayName
    }

    func choose(sound n: Int) {
        guard let item = av.currentItem, sounds.indices.contains(n) else { return }
        sound = n
        Task {
            guard let group = await item.group(.audible), group.options.indices.contains(n) else { return }
            item.select(group.options[n], in: group)
        }
    }

    private func findSubtitles(_ path: String, turn: Int) {
        Task { [weak self] in
            guard let core = self?.store.core else { return }
            let found = await core.subtitleFiles(videoPath: path)
            guard let self, self.turn == turn else { return }
            subtitleFiles = found
            chooseFirstCaption()
        }
    }

    /// Subtitles somebody put next to a film are there to be read: those in the user's language, or
    /// the only ones. What the user chose stays.
    private func chooseFirstCaption() {
        guard media?.isFile == true, caption == .off, !captionTouched else { return }
        let wants = store.settings?.mobile.tube.captionsLanguage ?? ""
        let own = [wants, Language.shared.code].filter { !$0.isEmpty }
        func fits(_ code: String?) -> Bool { code.map { c in own.contains { c.lowercased().hasPrefix($0.prefix(2).lowercased()) } } ?? false }
        if let n = subtitleFiles.firstIndex(where: { fits($0.language) }) ?? (subtitleFiles.count == 1 && subtitleFiles[0].language == nil ? 0 : nil) {
            choose(caption: .file(subtitleFiles[n].path), byUser: false)
        }
    }

    @ObservationIgnored private var captionTouched = false

    func add(subtitles path: String) {
        if !subtitleFiles.contains(where: { $0.path == path }) { subtitleFiles.append(SubtitleFile(path: path, language: nil)) }
        choose(caption: .file(path))
    }

    func choose(caption new: CaptionChoice, byUser: Bool = true) {
        if byUser { captionTouched = true }
        captionTask?.cancel()
        caption = new
        cues = nil
        line = nil
        words?.stop()
        words = nil
        guard let core = store.core else { return }
        let turn = turn
        switch new {
        case .off: break
        case .inside(let n):
            guard let item = av.currentItem else { return }
            words = LegibleWords(item, option: n) { [weak self] in if self?.caption == new { self?.line = $0 } }
        case .online(let n):
            guard let list = playback?.captions, list.indices.contains(n) else { return caption = .off }
            let one = list[n]
            read(turn, byUser) { try await core.captionCues(caption: one) }
        case .file(let path): read(turn, byUser) { try await core.subtitleCues(path: path) }
        }
    }

    private func read(_ turn: Int, _ byUser: Bool, _ load: @escaping () async throws -> [Cue]) {
        captionTask = Task { [weak self] in
            do {
                let list = CueList(try await load())
                guard let self, self.turn == turn, !Task.isCancelled else { return }
                cues = list
                showLine()
            } catch {
                guard let self, self.turn == turn, !Task.isCancelled else { return }
                caption = .off
                if byUser { notices.fail(error) }
            }
        }
    }

    private func showLine() {
        guard let cues else { return }
        let new = cues.text(at: clock.time)
        if new != line { line = new }
    }

    // ----- the sleep timer

    func set(sleep new: SleepTimer?) {
        sleepOff()
        sleep = new
        guard case .at(let date) = new else { return }
        sleepTask = Task { [weak self] in
            // The last seconds get quieter instead of ending in the middle of a word.
            try? await Task.sleep(for: .seconds(max(0, date.timeIntervalSinceNow - 6)))
            for i in stride(from: 10, through: 0, by: -1) {
                guard !Task.isCancelled else { return }
                self?.av.volume = (self?.volume ?? 1) * Float(i) / 10
                try? await Task.sleep(for: .milliseconds(max(0, min(600, Int(date.timeIntervalSinceNow * 100)))))
            }
            guard !Task.isCancelled, let self else { return }
            pause()
            sleepOff()
        }
    }

    private func sleepOff() {
        sleepTask?.cancel()
        sleepTask = nil
        sleep = nil
        av.volume = volume
    }

    // ----- the clock

    private func tick(_ time: Double) {
        guard let media, let item = av.currentItem, item.status == .readyToPlay else { return }
        if hasPicture { if !seen { lookForPicture(item) } else if surface.window == nil { surface.settle() } }
        // Everything that shows the time is drawn again with it: twice a second is enough for that.
        // Subtitles and the parts to skip come on time.
        let exact = cues != nil || !media.skips.isEmpty
        if !seeking, nextSeek == nil, time.isFinite, begin == nil, exact || abs(time - clock.time) >= 0.4 { clock.time = time }
        if live, let range = item.seekableTimeRanges.last?.timeRangeValue, range.end.seconds.isFinite, range.duration.seconds > 90 { clock.length = range.end.seconds }
        let end = item.loadedTimeRanges.map(\.timeRangeValue).first { $0.start.seconds <= clock.time + 1 && $0.end.seconds >= clock.time }?.end.seconds ?? clock.time
        if abs(end - clock.loaded) > 0.5 { clock.loaded = end }
        showLine()
        if !seeking { jump(media) }
        settle()
        if clock.length > 0, clock.length - clock.time < 40 { lookAhead() }
        if state == .playing, Date().timeIntervalSince(told) > 5 { tell(media) }
        // A renewed stream that has played for a while may be renewed again.
        if let renewed, state == .playing, Date().timeIntervalSince(renewed) > 120 { self.renewed = nil }
    }

    /// Waiting too long usually means that the addresses died, most often with a change of network.
    private func watchWaiting() {
        guard state == .waiting || state == .opening && open != nil, media?.path == nil, let since = stalled ?? openedAt else { return }
        let waited = Date().timeIntervalSince(since)
        if store.link != .offline, waited > (linkChanged ? 6 : 25) {
            stalled = Date()
            if !renew(), waited > 45 { broken(nil) }
        }
    }

    @ObservationIgnored private var openedAt: Date?

    private func jump(_ media: PlayerMedia) {
        guard state == .playing, clock.dragged == nil, let part = media.skips.first(where: { clock.time >= $0.start && clock.time < $0.end - 0.7 }), part != spared else { return }
        seek(to: part.end)
        skipped = part
        skipTask?.cancel()
        skipTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(4))
            if !Task.isCancelled { self?.skipped = nil }
        }
    }

    /// The part the user went back into.
    @ObservationIgnored private var spared: PlayerMedia.Skip?

    /// Back into what was jumped over.
    func unskip() {
        guard let part = skipped else { return }
        spared = part
        skipped = nil
        seek(to: part.start)
    }

    private func tell(_ media: PlayerMedia) {
        told = Date()
        let length = live ? nil : clock.length > 0 ? clock.length : nil
        media.heard(.position(clock.time, of: length))
        if let fileKey, let length, store.settings?.mobile.player.remember ?? true { positions.save(fileKey, at: clock.time, length: length) }
    }

    private func ended() {
        guard let media else { return }
        clock.time = clock.length
        if let fileKey { positions.save(fileKey, at: clock.length, length: clock.length) }
        media.heard(.position(clock.length, of: clock.length > 0 ? clock.length : nil))
        media.heard(.ended)
        if sleep == .end {
            sleepOff()
        } else if again == .one {
            seek(to: 0)
            return play()
        } else if continues, hasNext {
            return go(to: place + 1)
        } else if again == .all {
            if queue.count > 1 { return go(to: 0) }
            seek(to: 0)
            return play()
        }
        wanted = false
        state = .ended
        nowPlaying.update()
    }

    // ----- pages and the window

    /// A page with the player came to the screen, or left it.
    func page(_ on: Bool) { pages = max(0, pages + (on ? 1 : -1)) }

    func float(_ on: Bool) { if floating != on { floating = on } }

    func firstPicture() {
        guard !seen else { return }
        LastRun.step("player: the picture is there")
        seen = true
        settle()
        // Only now the small window over other apps is prepared: it takes the same layer.
        applyBackground()
    }

    /// The time runs and no word came about the first picture.
    private func lookForPicture(_ item: AVPlayerItem) {
        let size = item.presentationSize
        if size.width > 0, shape != size { shape = size }
        surface.settle()
        let shown = surface.window != nil && !surface.bounds.isEmpty && UIApplication.shared.applicationState == .active
        switch watch.look(runs: av.timeControlStatus == .playing && size.width > 0 && shown && !floating, ready: surface.pictures.isReadyForDisplay) {
        case .wait: break
        case .seen: firstPicture()
        case .help(let n):
            let what = "player: it runs without a picture, \(n == 1 ? "the layer gets the player again" : "a new layer")"
            LastRun.step(what)
            appLog(level: "warn", message: what)
            if n == 1 { surface.giveAgain(av) } else { pip.forget(); surface.renew(av); watchPictures() }
        }
    }

    /// Whether it goes on when Prism isn't on the screen.
    var playsBehind: Bool {
        guard let s = store.settings?.mobile else { return true }
        return media?.isFile == false ? s.tube.background : s.player.background
    }

    func applyBackground() {
        #if !ISIM
        av.audiovisualBackgroundPlaybackPolicy = playsBehind ? .continuesIfPossible : .pauses
        #endif
        let floats = store.settings?.mobile.tube.pip ?? true
        pip.automatic = seen && hasPicture && floats && (media?.isFile == false || playsBehind)
    }

    // ----- the system

    private func follow<O: NSObject, V>(_ o: O, _ path: KeyPath<O, V> & Sendable, now: Bool = false, _ run: @escaping @MainActor @Sendable () -> Void) -> NSKeyValueObservation {
        o.observe(path, options: now ? [.initial, .new] : [.new]) { _, _ in DispatchQueue.main.async { MainActor.assumeIsolated(run) } }
    }

    private func connect() {
        guard ticking == nil else { return }
        watchPlayer()
        nowPlaying.start()

        func on(_ name: Notification.Name, _ run: @escaping @MainActor @Sendable (Note) -> Void) {
            // Not with `queue: .main`: then the thread it comes on waits for the main one, and may
            // hold what the player needs there.
            listening.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { n in
                let note = Note(n)
                OnMain.run { run(note) }
            })
        }
        on(AVAudioSession.interruptionNotification) { [weak self] in self?.interruption($0) }
        on(AVAudioSession.routeChangeNotification) { [weak self] n in
            // Headphones are gone: nobody else should hear it.
            if n.reason == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue, self?.isOn == true { self?.pause() }
        }
        on(AVAudioSession.mediaServicesWereResetNotification) { [weak self] _ in self?.rebuild() }
        on(AVPlayerItem.didPlayToEndTimeNotification) { [weak self] n in if n.item == self?.itemID { self?.ended() } }
        on(AVPlayerItem.failedToPlayToEndTimeNotification) { [weak self] n in if n.item == self?.itemID { self?.broken(nil) } }
        on(AVPlayerItem.newErrorLogEntryNotification) { [weak self] n in if n.item == self?.itemID { self?.readErrors() } }
        on(UIApplication.didEnterBackgroundNotification) { [weak self] _ in
            guard let self, let media else { return }
            tell(media)
            if !playsBehind, !floating, isOn { pause() }
        }
        on(UIApplication.willResignActiveNotification) { [weak self] _ in self?.applyBackground() }
        watchLink()
    }

    private func watchPlayer() {
        ticking = av.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 5), queue: .main) { [weak self] time in
            let secs = time.seconds
            MainActor.assumeIsolated { self?.tick(secs) }
        }
        marks = [
            follow(av, \.timeControlStatus) { [weak self] in self?.followStatus() },
        ]
        watchPictures()
    }

    private func watchPictures() {
        ready = follow(surface.pictures, \.isReadyForDisplay, now: true) { [weak self] in
            guard let self, surface.pictures.isReadyForDisplay, av.currentItem != nil else { return }
            firstPicture()
        }
    }

    private var itemID: ObjectIdentifier? { av.currentItem.map(ObjectIdentifier.init) }

    /// What a notification says, taken out of it where it came.
    private nonisolated struct Note: Sendable {
        let item: ObjectIdentifier?
        let kind: UInt?
        let options: UInt
        let reason: UInt?

        init(_ n: Notification) {
            item = (n.object as? AVPlayerItem).map(ObjectIdentifier.init)
            kind = n.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            options = n.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
            reason = n.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt
        }
    }

    /// A call, an alarm, another app that plays.
    private func interruption(_ n: Note) {
        switch n.kind.flatMap(AVAudioSession.InterruptionType.init(rawValue:)) {
        case .began:
            guard isOn else { return }
            pause()
            interrupted = true
        case .ended:
            guard interrupted else { return }
            interrupted = false
            if AVAudioSession.InterruptionOptions(rawValue: n.options).contains(.shouldResume) { play() }
        default: break
        }
    }

    /// The system's media service crashed and forgot everything, which also happens after days. The old
    /// player is dead then: there is a new one, at the same moment, and it waits for the user, as Apple
    /// asks (developer.apple.com/documentation/avfaudio/avaudiosession/mediaserviceswereresetnotification).
    private func rebuild() {
        guard media != nil, state != .empty else { return }
        LastRun.step("player: the system lost its media service")
        let at = clock.time
        if let ticking { av.removeTimeObserver(ticking) }
        itemMarks = []
        marks = []
        pip.forget()
        av.replaceCurrentItem(with: nil)
        av = AVPlayer()
        av.isMuted = muted
        av.volume = volume
        surface.show(av)
        watchPlayer()
        wanted = false
        load(from: at)
    }

    private func readErrors() {
        guard let last = av.currentItem?.errorLog()?.events.last, media?.path == nil else { return }
        // 403 and 410: the addresses are over. -12660 is the player's own number for it.
        if [403, 410, -12660, -12938].contains(last.errorStatusCode), !wantsNothing { _ = renew() }
    }

    private var wantsNothing: Bool { state == .ended || state == .empty }

    private func watchLink() {
        link = store.link
        waiting?.cancel()
        waiting = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(2))
                guard let self, state != .empty else { return }
                if state == .opening { openedAt = openedAt ?? Date() } else { openedAt = nil }
                if store.link != link {
                    link = store.link
                    if store.link != .offline { linkChanged = true }
                }
                watchWaiting()
            }
        }
    }

    @ObservationIgnored private var waiting: Task<Void, Never>?
}

/// The sound of the whole app, changed away from the main thread: the system can take its time.
nonisolated enum AudioSession {
    static let queue = DispatchQueue(label: "prism.audio", qos: .userInitiated)
    /// The player has the sound, also while it is paused. This and the next one only on `queue`.
    nonisolated(unsafe) private(set) static var taken = false
    /// What keeps Prism awake (`Silence`).
    nonisolated(unsafe) static var silence: AVAudioPlayer?

    static func take(video: Bool) {
        queue.async {
            taken = true
            let s = AVAudioSession.sharedInstance()
            let mode: AVAudioSession.Mode = video ? .moviePlayback : .default
            // One that mixes with other apps has no place on the lock screen.
            if s.category != .playback || s.mode != mode || s.categoryOptions.contains(.mixWithOthers) { try? s.setCategory(.playback, mode: mode) }
            try? s.setActive(true)
        }
    }

    /// Other apps may go on with their music.
    static func free() {
        queue.async {
            taken = false
            let s = AVAudioSession.sharedInstance()
            // Without any sound the system would put Prism to sleep in the middle of a download.
            if silence != nil { try? s.setCategory(.playback, options: .mixWithOthers) } else { try? s.setActive(false, options: .notifyOthersOnDeactivation) }
        }
    }
}

/// Waits for something only so long. What takes longer is left behind.
nonisolated enum Deadline {
    static func run<T: Sendable>(_ time: Duration, _ work: @escaping @Sendable () async throws -> T) async -> T? {
        let wait = Locked<CheckedContinuation<T?, Never>?>(nil)
        @Sendable func answer(_ value: T?) { wait.withLock { w in defer { w = nil }; return w }?.resume(returning: value) }
        return await withCheckedContinuation { c in
            wait.withLock { $0 = c }
            let task = Task { answer(try? await work()) }
            Task {
                try? await Task.sleep(for: time)
                task.cancel()
                answer(nil)
            }
        }
    }
}
