import PrismCore
import SwiftUI

/// One second after another for everything that counts down on the screen, together. Without anybody who
/// looks it doesn't run.
@Observable
final class Tick {
    static let shared = Tick()

    private(set) var turn = 0
    @ObservationIgnored private var looks = 0
    @ObservationIgnored private var clock: Task<Void, Never>?
    var runs: Bool { clock != nil }

    /// Runs as long as the task of the caller.
    func follow() async {
        looks += 1
        if clock == nil { clock = Task { [weak self] in await self?.run() } }
        while !Task.isCancelled { try? await Task.sleep(for: .seconds(3600)) }
        looks -= 1
        guard looks == 0 else { return }
        clock?.cancel()
        clock = nil
    }

    private func run() async {
        while !Task.isCancelled {
            // At whole seconds of the clock: steps of one length, and no number is left out.
            let part = Date.now.timeIntervalSince1970.truncatingRemainder(dividingBy: 1)
            try? await Task.sleep(for: .seconds(part > 0.95 ? 2 - part : 1 - part))
            if !Task.isCancelled { turn &+= 1 }
        }
    }
}

/// Text with the seconds until a download is tried again (`Progress.said`). Only it is drawn once a second,
/// and only while there is something to count, it is on the screen and Prism is in front.
struct Counting<Content: View>: View {
    let progress: PrismCore.Progress
    @ViewBuilder let content: (Date) -> Content
    @Environment(\.isShown) private var shown
    @Environment(\.scenePhase) private var phase

    var body: some View {
        let now = Date.now
        let on = shown && phase == .active && progress.wait(now) != nil
        // Read, so that it is drawn again with it.
        let _ = on ? Tick.shared.turn : 0
        content(now).task(id: on) { if on { await Tick.shared.follow() } }
    }
}
