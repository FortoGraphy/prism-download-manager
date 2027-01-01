import PrismCore
import PrismShared
import SwiftUI

/// What the core wants to know before it downloads something shared or opened from elsewhere.
struct AskPanel: View {
    @State private var form: AddForm
    @Environment(Navigation.self) private var nav
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    init(ask: Ask) { _form = State(initialValue: Self.form(ask)) }

    /// Another quality of a download that is here: the new one takes its place in one step.
    static func form(_ ask: Ask) -> AddForm {
        let form = AddForm(ask)
        if case .video(let f) = form { f.replaces = NewQuality.shared.waits(f.url) }
        return form
    }

    var body: some View {
        Panel(form.title, height: form.isLong ? .tall : .fit) {
            AddFormView(form: form)
        } footer: {
            // The core says by itself that something shared was added.
            AddFormFooter(form: form) { _ in
                // The core has put it in the place of the old one, which must not start again now.
                if case .video(let f) = form { _ = NewQuality.shared.take(f.url) }
                nav.closed()
            }
        }
        // A download that failed tries again by itself after a while; not while its quality is being picked.
        .onChange(of: waiting?.isRunning == true) { if let i = waiting, i.isRunning { Task { await actions.pause([i.id]) } } }
        .onDisappear {
            if case .video(let f) = form, let old = NewQuality.shared.take(f.url) { Task { await actions.start([old]) } }
        }
    }

    /// The download whose quality this asks for again.
    private var waiting: Item? {
        guard case .video(let f) = form else { return nil }
        return NewQuality.shared.waits(f.url).flatMap { store.item($0) }
    }
}
