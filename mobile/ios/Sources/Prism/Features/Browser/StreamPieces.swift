import Foundation
import PrismCore

/// Players load a video as a list of streams and hundreds of small pieces. Only the whole video
/// is worth offering, so what belongs to a stream found earlier is left out.
nonisolated enum StreamPieces {
    private static let lists: Set<String> = ["m3u8", "mpd"]
    private static let pieces: Set<String> = ["mp4", "m4s", "m4v", "m4a", "ts", "webm", "aac", "mp3", "vtt"]

    /// `links` in the order in which the page loaded them.
    static func without(_ links: [PageLink]) -> [PageLink] {
        var streams: [Place] = []
        return links.filter { link in
            // What stands in the page itself (a player, a link) is meant for people.
            guard link.tag == "request", let place = Place(link.url) else { return true }
            if lists.contains(place.ext) {
                if streams.contains(where: { $0.holds(place) }) { return false }
                streams.append(place)
                return true
            }
            return !(pieces.contains(place.ext) && streams.contains { $0.holds(place) })
        }
    }

    private struct Place {
        let host: String
        let folders: [Substring]
        let ext: String

        init?(_ url: String) {
            guard let c = URLComponents(string: url), let host = c.host else { return nil }
            self.host = host
            let parts = c.percentEncodedPath.split(separator: "/")
            folders = Array(parts.dropLast())
            ext = parts.last.flatMap { name in name.lastIndex(of: ".").map { name[name.index(after: $0)...].lowercased() } } ?? ""
        }

        /// The other one belongs to the same video: it lies in this one's folder, or both lie in a
        /// folder named by an ID.
        func holds(_ other: Place) -> Bool {
            guard host == other.host else { return false }
            let shared = zip(folders, other.folders).prefix { $0 == $1 }.map(\.0)
            if shared.count == folders.count, !folders.isEmpty { return true }
            return shared.contains(where: Self.isID)
        }

        /// "d62ae05f-fdd9-44ca-…", "a81bc81b0dead4e5"; not "videos" or "2024".
        private static func isID(_ s: Substring) -> Bool {
            s.count >= 12 && s.contains(where: \.isNumber) && s.filter { $0.isLetter || $0.isNumber }.count >= 12
        }
    }
}
