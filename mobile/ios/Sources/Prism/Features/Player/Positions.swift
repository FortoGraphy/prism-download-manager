import Foundation
import PrismShared

/// Where the user stopped in long files. The whole thing is one small file.
nonisolated final class Positions: Sendable {
    static let shared = Positions(Folders.data.appendingPathComponent("player.json"))

    struct Mark: Codable, Equatable, Sendable {
        var at: Double
        var length: Double
        var when: Date
    }

    /// Shorter files start from the beginning: songs and clips.
    static let long = 600.0
    private static let most = 400

    private let file: URL
    private let marks = Locked<[String: Mark]?>(nil)
    private let disk = DispatchQueue(label: "prism.positions", qos: .utility)

    init(_ file: URL) { self.file = file }

    /// The name and size: the folder of the app has another path after every update.
    static func key(_ path: String, size: UInt64) -> String { "\((path as NSString).lastPathComponent)|\(size)" }

    private func all(_ marks: inout [String: Mark]?) -> [String: Mark] {
        if let marks { return marks }
        let read = (try? Data(contentsOf: file)).flatMap { try? JSONDecoder().decode([String: Mark].self, from: $0) } ?? [:]
        marks = read
        return read
    }

    func mark(_ key: String) -> Mark? { marks.withLock { all(&$0)[key] } }

    /// Near the start and the end there is nothing to come back to.
    func save(_ key: String, at: Double, length: Double) {
        guard at.isFinite, length.isFinite, length >= Self.long else { return }
        let copy = marks.withLock { m -> [String: Mark] in
            var all = all(&m)
            if at < 15 || at > length - max(20, length * 0.03) {
                all[key] = nil
            } else {
                all[key] = Mark(at: at, length: length, when: Date())
            }
            if all.count > Self.most, let oldest = all.min(by: { $0.value.when < $1.value.when }) { all[oldest.key] = nil }
            m = all
            return all
        }
        // One after another, so the last one written is the last one.
        disk.async { [file] in
            guard let data = try? JSONEncoder().encode(copy) else { return }
            try? data.write(to: file, options: .atomic)
        }
    }

    func waitForDisk() { disk.sync {} }
}
