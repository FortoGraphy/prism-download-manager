import ActivityKit
import Foundation

/// The Live Activity on the lock screen and in the Dynamic Island. The app writes ready texts in
/// its own language, so the widget only draws. All of it must stay under 4 KB.
public struct DownloadActivity: ActivityAttributes {
    public struct ContentState: Codable, Hashable, Sendable {
        public enum Phase: String, Codable, Hashable, Sendable { case running, waiting, paused, done, failed }

        /// One of up to four beams.
        public struct Beam: Codable, Hashable, Sendable {
            /// 0…1; nil when the size isn't known.
            public var fraction: Double?
            /// Its colour (`Theme.ray`).
            public var ray: Int

            public init(fraction: Double?, ray: Int) {
                self.fraction = fraction
                self.ray = ray
            }
        }

        public var phase: Phase
        /// The file's name, or "3 downloads".
        public var title: String
        /// "45 % · 12,4 z 27,0 MB".
        public var detail: String
        /// "3,2 MB/s".
        public var speed: String
        /// "4m 05s left".
        public var left: String
        public var beams: [Beam]
        /// For the reader of the screen: one sentence with all of it.
        public var spoken: String

        public init(phase: Phase, title: String, detail: String, speed: String, left: String, beams: [Beam], spoken: String) {
            self.phase = phase
            // A name of any length must not push the state over the limit.
            self.title = String(title.prefix(120))
            self.detail = String(detail.prefix(120))
            self.speed = speed
            self.left = left
            self.beams = Array(beams.prefix(4))
            self.spoken = String(spoken.prefix(300))
        }

        /// All beams as one, for the small ring.
        public var fraction: Double? {
            let known = beams.compactMap(\.fraction)
            return known.isEmpty || known.count < beams.count ? nil : known.reduce(0, +) / Double(known.count)
        }
    }

    public var accent: String
    public var customAccent: String

    public init(accent: String, customAccent: String) {
        self.accent = accent
        self.customAccent = customAccent
    }
}
