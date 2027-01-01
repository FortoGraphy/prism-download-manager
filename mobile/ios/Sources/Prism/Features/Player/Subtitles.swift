import Foundation
import PrismCore

/// The lines of one caption, ready to be asked "what is said now" many times a second.
nonisolated struct CueList: Sendable {
    private let cues: [Cue]

    init(_ cues: [Cue]) { self.cues = cues.sorted { $0.startMs < $1.startMs } }

    var isEmpty: Bool { cues.isEmpty }

    /// Everything said at this moment. Lines may overlap: two people speak at once.
    func text(at secs: Double) -> String? {
        guard secs.isFinite, secs >= 0 else { return nil }
        let now = UInt64(secs * 1000)
        // The first line that begins later than now.
        var low = 0, high = cues.count
        while low < high {
            let mid = (low + high) / 2
            if cues[mid].startMs <= now { low = mid + 1 } else { high = mid }
        }
        var found: [String] = []
        var i = low - 1
        // Ten minutes: longer than any line stays.
        while i >= 0, found.count < 4, now - cues[i].startMs < 600_000 {
            if cues[i].endMs > now { found.append(cues[i].text) }
            i -= 1
        }
        return found.isEmpty ? nil : found.reversed().joined(separator: "\n")
    }
}
