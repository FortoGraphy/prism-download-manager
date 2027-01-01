import Foundation
import Observation
import PrismCore
import PrismShared

/// One thing to play: a file in the phone, or a stream the core finds first.
struct PlayerMedia: Identifiable {
    enum Source {
        /// The path of a file.
        case file(String)
        /// Something online. `load(fresh)` is `Core.tubePlay`; `fresh` = the addresses from before
        /// don't work any more. The player calls it when it needs it, never twice at once.
        case stream(load: (_ fresh: Bool) async throws -> Playback)
    }

    enum Event {
        /// Every few seconds, on a pause, after a jump and before the player goes on to something
        /// else. Seconds; the length is missing for live streams.
        case position(Double, of: Double?)
        /// It played to its end.
        case ended
        case failed(Problem)
    }

    /// Something in the video the player jumps over by itself: a sponsored part.
    struct Skip: Equatable {
        var start: Double
        var end: Double
        /// Said when it happens: "Sponsor skipped".
        var title: String
    }

    struct Chapter: Equatable {
        var start: Double
        var title: String
    }

    /// The ID of a download or the path of a file; for a stream the ID of the video.
    let id: String
    var title: String
    /// The channel, or facts about the file.
    var detail: String?
    /// The picture until the video starts, and the cover of music: an address or a picture's path.
    var picture: String?
    /// There is no picture to watch: the cover is shown instead.
    var music = false
    var source: Source
    /// Where to begin, in seconds. Without it a stream begins where the core says and a file where
    /// the user stopped.
    var start: Double?
    var chapters: [Chapter] = []
    var skips: [Skip] = []
    /// What happens with it, on the main thread.
    var heard: (Event) -> Void = { _ in }
    /// The file it is, for its small picture.
    var file: LibraryFile?

    var isFile: Bool { path != nil }
    var path: String? { if case .file(let path) = source { path } else { nil } }
}

/// Why something doesn't play, and what can be done.
struct PlayerTrouble: Equatable {
    var problem: Problem
    /// The core can make a file the system plays: "mp4" or "m4a".
    var convert: String?
}

/// Which lines are shown over the picture.
enum CaptionChoice: Hashable {
    case off
    /// One of `Playback.captions`.
    case online(Int)
    /// A subtitle file.
    case file(String)
    /// Subtitles inside the file.
    case inside(Int)
}

/// The time of what is playing. On its own, so that only the slider is drawn again every moment.
@Observable
final class PlayerClock {
    /// Seconds.
    var time = 0.0
    /// 0 = not known yet.
    var length = 0.0
    /// The end of what is loaded.
    var loaded = 0.0
    /// The finger is on the slider: where it is.
    var dragged: Double?

    var shown: Double { dragged ?? time }
    var fraction: Double { length > 0 ? min(1, max(0, shown / length)) : 0 }
}

/// A moment when the sound stops by itself.
enum SleepTimer: Equatable {
    case at(Date)
    case end
}
