import SwiftUI

// A view is a value: whatever it holds, and everything written straight into its body, is copied on
// the stack of the main thread at every level above it. That stack has 1 MB. Two things keep it small;
// the third (`measured`) keeps the work of the layout small.

/// A piece of a screen as a view of its own. Its content is made when its turn comes, and isn't a part
/// of the value of the view around it.
struct Part<Content: View>: View {
    @ViewBuilder let make: () -> Content
    var body: some View { make() }
}

/// A big record in a view, kept behind a reference: `@Held var item: Item`.
@propertyWrapper
nonisolated struct Held<Value> {
    private let box: Box<Value>
    init(wrappedValue: Value) { box = Box(wrappedValue) }
    var wrappedValue: Value { box.value }
}

nonisolated private final class Box<Value> {
    let value: Value
    init(_ value: Value) { self.value = value }
}

nonisolated extension Box: Sendable where Value: Sendable {}
nonisolated extension Held: Sendable where Value: Sendable {}

nonisolated extension Held: Equatable where Value: Equatable {
    static func == (a: Self, b: Self) -> Bool { a.box === b.box || a.box.value == b.box.value }
}

extension View {
    /// Measured once for every size it is offered. A stack asks each child several times (how small,
    /// how large, and then how large with what is left), and in stacks inside stacks these questions
    /// multiply: at the border of a card or a row they end here.
    func measured() -> some View { Measured { self } }
}

nonisolated struct Measured: Layout {
    struct Known {
        var sizes: [(offered: ProposedViewSize, size: CGSize)] = []
    }

    func makeCache(subviews _: Subviews) -> Known { Known() }

    func updateCache(_ known: inout Known, subviews _: Subviews) { known.sizes = [] }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache known: inout Known) -> CGSize {
        if let size = known.sizes.first(where: { $0.offered == proposal })?.size { return size }
        let size = subviews.reduce(CGSize.zero) { all, view in
            let one = view.sizeThatFits(proposal)
            return CGSize(width: max(all.width, one.width), height: max(all.height, one.height))
        }
        known.sizes.append((proposal, size))
        return size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache _: inout Known) {
        for view in subviews { view.place(at: bounds.origin, proposal: proposal) }
    }
}
