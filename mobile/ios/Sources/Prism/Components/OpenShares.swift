import PrismCore
import PrismShared
import SwiftUI

/// What was shared to Prism and isn't over yet: still being read, waiting for an answer, or
/// failed. Each goes away when the user answers it, tries again or closes it.
struct OpenShares: View {
    @Environment(PrismStore.self) private var store

    /// A question that is open as a sheet has its card here too: something else can take the
    /// place of the sheet. Closing the sheet itself is an answer, and the card goes with it.
    var body: some View {
        let open = Self.open(store)
        if !open.isEmpty {
            VStack(spacing: 8) { ForEach(open, id: \.id) { ShareCard(share: $0) } }
        }
    }

    /// What is still being read has its row in the list already, with the same ID.
    static func open(_ store: PrismStore) -> [ShareUpdate] {
        store.shares.filter { if case .working = $0.state { store.item($0.id) == nil } else { true } }
    }
}

private struct ShareCard: View {
    @Held var share: ShareUpdate
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        HStack(spacing: 12) {
            mark.frame(width: 28)
            VStack(alignment: .leading, spacing: 2) {
                Text(share.title).type(.strong).lineLimit(letters.isAccessibilitySize ? 2 : 1).truncationMode(.middle)
                Text(about).type(.caption).foregroundStyle(failed ? theme.danger : theme.text2)
                    // The end of it says what helps.
                    .lineLimit(failed || letters.isAccessibilitySize ? 10 : 3)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .combine)
            switch share.state {
            case .asking(let ask): ActionButton(t("Choose"), kind: .ghost, small: true) { nav.ask(ask, share: share.id) }
            case .failed: IconButton("retry", t("Try again"), kind: .accent) { await actions.retry(share: share.id) }
            default: EmptyView()
            }
            if case .working = share.state {} else {
                IconButton("close", t("Close"), kind: .bare) { actions.done(share: share.id) }
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, 4)
        .padding(.vertical, 8)
        .frame(minHeight: 60)
        .surface(.card)
        .cardPlate(radius: 18)
    }

    private var failed: Bool {
        if case .failed = share.state { return true }
        return false
    }

    @ViewBuilder private var mark: some View {
        switch share.state {
        case .working: ProgressView().tint(theme.accent)
        case .failed: Icon("warning", size: 22).foregroundStyle(theme.warning)
        default: Icon("link", size: 22).foregroundStyle(theme.accent)
        }
    }

    private var about: String {
        switch share.state {
        case .working: t("Finding out what it is…")
        case .asking(let ask): if case .file(let c) = ask { c.needsAuth ? t("The server wants a user name and password.") : t("Confirm the download") } else { t("Choose what to download") }
        case .failed(let text, _, _): t(text)
        case .page: t("There is nothing to download at this address, but the page may have something.")
        case .started, .already, .files: ""
        }
    }
}
