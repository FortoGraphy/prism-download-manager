import SwiftUI

/// How much of a long list is on the screen's tree. A list of the system makes only the rows that can be
/// seen; this makes sure of it wherever a thousand files or downloads may be, whatever the system does:
/// the first sixty, and sixty more each time the end of them comes near.
nonisolated struct Reel: Equatable, Sendable {
    static let step = 60
    private(set) var most = Reel.step

    func cut<T>(_ all: [T]) -> ArraySlice<T> { all.prefix(most) }
    func isCut(_ count: Int) -> Bool { count > most }

    mutating func more() { most += Self.step }
    /// So that this one is among them, with something after it.
    mutating func reach(_ index: Int) { most = max(most, index + Self.step / 2) }
    mutating func rewind() { most = Self.step }
}

/// Stands after the rows of a list that is cut and brings more of them, before anybody can see its end.
struct ReelEnd: View {
    @Binding var reel: Reel
    let count: Int
    @Environment(\.room) private var room

    private nonisolated struct Place: Equatable { let near: Bool, most: Int }

    var body: some View {
        if reel.isCut(count) {
            Color.clear.frame(height: 1).accessibilityHidden(true)
                // With `most`, so it asks again when the new rows still don't fill the window.
                .onGeometryChange(for: Place.self) { [far = room.size.height * 2.5, most = reel.most] in Place(near: $0.frame(in: .global).minY < far, most: most) } action: { if $0.near { reel.more() } }
        }
    }
}
