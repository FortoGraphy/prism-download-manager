import PrismShared
import SwiftUI

/// What every sheet of the app is made of: a title, content that scrolls when it is long, and
/// buttons that stay at the bottom.
///
///     .sheet(isPresented: $open) {
///         Panel(t("Add download")) { … } footer: { ActionButton(…) }
///     }
///
/// On a phone it is as high as its content (or `.tall`), on an iPad a form in the middle, and in
/// `Columns` the column beside the list.
struct Panel<Content: View, Footer: View>: View {
    enum Height {
        /// As much as the content needs.
        case fit
        /// Half of the screen, and all of it when pulled up.
        case half
        case tall
    }

    let title: String
    var height: Height
    /// The user has written or picked something: a swipe down doesn't throw it away.
    var keep: Bool
    /// Set when it stands in the second column of `Columns` instead of a sheet.
    var column: Column?
    /// Instead of the title, beside the button that closes it.
    var head: AnyView?
    /// One step back inside of the panel.
    var back: (() -> Void)?
    /// What to do here, under the title.
    var subtitle: String?
    let content: Content
    let footer: Footer

    init(
        _ title: String, subtitle: String? = nil, height: Height = .fit, keep: Bool = false, column: Column? = nil, head: AnyView? = nil, back: (() -> Void)? = nil,
        @ViewBuilder content: () -> Content, @ViewBuilder footer: () -> Footer
    ) {
        self.title = title
        self.subtitle = subtitle
        self.height = height
        self.keep = keep
        self.column = column
        self.head = head
        self.back = back
        self.content = content()
        self.footer = footer()
    }

    @Environment(\.theme) private var theme
    @Environment(\.dismiss) private var dismiss
    @Environment(\.room) private var room
    @Environment(\.calm) private var calm
    @Environment(Notices.self) private var notices
    @State private var above: CGFloat = 64
    @State private var inside: CGFloat = 256
    @State private var below: CGFloat = 0
    /// Something has gone under the title.
    @State private var under = false
    /// The notice that was there when the sheet opened.
    @State private var earlier: UUID?
    @State private var opened = false
    @State private var hook = SheetHook()

    var body: some View {
        if column != nil {
            parts.background(theme.overlay.ignoresSafeArea())
        } else {
            parts
                .modifier(SheetSize(detents: room.kind == .narrow ? detents : nil))
                .modifier(SheetBack(glass: theme.glass && height != .tall))
                .interactiveDismissDisabled(keep)
                .background { SheetHookView(hook: hook).frame(width: 1, height: 1).accessibilityHidden(true) }
                .onAppear {
                    earlier = notices.current?.id
                    opened = true
                    hook.opened(true)
                }
                .onDisappear { hook.opened(false) }
        }
    }

    private var parts: some View {
        ScrollViewReader { reader in
            scroll.environment(\.reveal) { id in withAnimation(Moves.change(calm)) { reader.scrollTo(id, anchor: .top) } }
        }
    }

    private var scroll: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) { content }
            .surface(.card)
            .padding(.horizontal, 20)
            .padding(.top, 8)
            .padding(.bottom, Footer.self == EmptyView.self ? 24 : 12)
            .frame(maxWidth: 560)
            .frame(maxWidth: .infinity)
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { inside = $0 }
        }
        .scrollBounceBehavior(.basedOnSize)
        .onScrolled { y in if under != (y > 3) { under = y > 3 } }
        // It stays, with the way out in it.
        .safeAreaInset(edge: .top, spacing: 0) {
            top.background { fade(.bottom).opacity(under ? 1 : 0).animation(.easeOut(duration: 0.15), value: under) }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { above = $0 }
        }
        .modifier(BottomPart {
            VStack(spacing: 0) {
                if saysNotices { NoticeBar().padding(.bottom, Footer.self == EmptyView.self ? 16 : 10) }
                if Footer.self != EmptyView.self {
                    footer
                        .padding(.horizontal, 20)
                        .padding(.vertical, 12)
                        .aboveHomeIndicator()
                        .frame(maxWidth: 560)
                        .frame(maxWidth: .infinity)
                        .surface(.card)
                        .background(TapSink())
                        .background { fade(.top) }
                }
            }
            .animation(Moves.change(calm), value: notices.current?.id)
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { below = $0 }
        })
    }

    private var top: some View {
        HStack(alignment: head == nil ? .center : .top, spacing: 8) {
            if let back { IconButton("chevron-left", t("Back"), size: 20) { back() }.padding(.leading, -4).accessibilityIdentifier("panel.back") }
            if let head {
                head
            } else if !title.isEmpty {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).type(.title2, top: 34).accessibilityAddTraits(.isHeader)
                    if let subtitle { Text(subtitle).type(.label).foregroundStyle(theme.text2) }
                }
            }
            Spacer(minLength: 0)
            IconButton("close", t("Close"), size: 18) { if let column { column.close() } else { hook.leave(dismiss) } }.padding(.trailing, -4)
        }
        .surface(.card)
        .padding(.horizontal, 20)
        .padding(.top, 20)
        .padding(.bottom, 8)
        .frame(maxWidth: 560)
        .frame(maxWidth: .infinity)
    }

    /// Text that has gone under the title or the buttons must not be read through them. `edge`: where it
    /// ends softly, always over the same few points, however high that part is.
    private func fade(_ edge: VerticalEdge) -> some View {
        let soft = LinearGradient(colors: [theme.overlay.opacity(0), theme.overlay], startPoint: edge == .top ? .top : .bottom, endPoint: edge == .top ? .bottom : .top).frame(height: 18)
        return VStack(spacing: 0) {
            if edge == .top { soft }
            theme.overlay
            if edge == .bottom { soft }
        }
        .padding(edge == .top ? .top : .bottom, -16)
        .ignoresSafeArea(edges: edge == .top ? .bottom : .top)
        .allowsHitTesting(false)
    }

    /// What happens in a sheet is said in it, not under it. "Added to Prism" from the screen
    /// below isn't repeated; an error and Undo always are.
    private var saysNotices: Bool {
        guard column == nil, let n = notices.current else { return false }
        return opened && n.id != earlier || n.tone == .danger || n.button != nil
    }

    private var detents: Set<PresentationDetent> {
        switch height {
        case .fit: [.height(max(160, above + inside + below))]
        case .half: [.medium, .large]
        case .tall: [.large]
        }
    }
}

/// Where a sheet hangs in UIKit. SwiftUI closes it through the view that opened it; when that one is
/// gone meanwhile, nobody hears it and the sheet would stay for good.
final class SheetHook {
    weak var view: UIView?

    /// The panels that are open, the one on top last.
    @MainActor private static var open: [SheetHook] = []
    @MainActor static var top: SheetHook? { open.last { $0.view?.window != nil } }
    @MainActor func opened(_ on: Bool) {
        Self.open.removeAll { $0 === self }
        if on { Self.open.append(self) }
    }

    /// Closes the sheet for certain: what is still there after its time is taken away by UIKit.
    @MainActor func leave(_ dismiss: DismissAction) {
        dismiss()
        var next: UIResponder? = view
        while let r = next, (r as? UIViewController)?.presentingViewController == nil { next = r.next }
        guard let sheet = next as? UIViewController else { return }
        Task { [weak sheet] in
            // SwiftUI begins with it in the next frame, or never.
            try? await Task.sleep(for: .milliseconds(250))
            // Another panel may stand in the same sheet by now; that one stays.
            guard let sheet, view?.window != nil, !sheet.isBeingDismissed else { return }
            sheet.presentingViewController?.dismiss(animated: true, completion: nil)
        }
    }
}

extension DismissAction {
    /// Closes the panel on top, whose button this is. A plain `dismiss()` reaches nobody when the page
    /// that opened the panel is gone, as when the film that plays there is deleted.
    @MainActor func forSure() { if let top = SheetHook.top { top.leave(self) } else { self() } }
}

struct SheetHookView: UIViewRepresentable {
    let hook: SheetHook

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.isUserInteractionEnabled = false
        hook.view = view
        return view
    }

    func updateUIView(_ view: UIView, context: Context) { hook.view = view }
}

extension Panel where Footer == EmptyView {
    init(
        _ title: String, height: Height = .fit, keep: Bool = false, column: Column? = nil, head: AnyView? = nil, back: (() -> Void)? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.init(title, height: height, keep: keep, column: column, head: head, back: back, content: content) { EmptyView() }
    }
}

/// Buttons that stay at the bottom of a sheet. Since iOS 26 the content fades under them.
private struct BottomPart<Part: View>: ViewModifier {
    @ViewBuilder let part: Part

    func body(content: Content) -> some View {
        if #available(iOS 26, *) {
            content.safeAreaBar(edge: .bottom, spacing: 0) { part }
        } else {
            content.safeAreaInset(edge: .bottom, spacing: 0) { part }
        }
    }
}

/// What a sheet is made of: Liquid Glass (the system's own, when nothing else is said), frosted on
/// older systems, solid when glass is off. A sheet as high as the screen is always solid.
struct SheetBack: ViewModifier {
    let glass: Bool
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        if !glass {
            solid(content)
        } else if #available(iOS 26, *) {
            #if ISIM
            // It has no glass for sheets and would paint them black.
            solid(content)
            #else
            content
            #endif
        } else {
            #if ISIM
            solid(content)
            #else
            content.presentationBackground { Rectangle().fill(.regularMaterial).overlay(theme.overlay.opacity(theme.dark ? 0.72 : 0.66)) }
            #endif
        }
    }

    /// Also behind the content itself: a sheet that is pulled up keeps its colour everywhere.
    private func solid(_ content: Content) -> some View {
        content.background { theme.overlay.ignoresSafeArea() }.presentationBackground(theme.overlay)
    }
}

/// The second column of `Columns`. A panel that can stand there reads `\.column` and hands it to
/// `Panel(column:)`. Sheets opened from it don't, so they stay sheets.
struct Column {
    var close: () -> Void
}

private struct ColumnKey: EnvironmentKey {
    static let defaultValue: Column? = nil
}

private struct RevealKey: EnvironmentKey {
    static let defaultValue: @MainActor (String) -> Void = { _ in }
}

extension EnvironmentValues {
    /// Scrolls the panel so that the part with this id is at its top, as far as there is something
    /// under it. Where all of it fits, nothing moves.
    var reveal: @MainActor (String) -> Void {
        get { self[RevealKey.self] }
        set { self[RevealKey.self] = newValue }
    }

    var column: Column? {
        get { self[ColumnKey.self] }
        set { self[ColumnKey.self] = newValue }
    }
}

/// A list and, on wide windows, what is picked in it beside it. In narrower windows only the list
/// is here; the same detail is then a sheet or a pushed screen (see `Navigation.show`).
struct Columns<Main: View, Detail: View>: View {
    /// Something is picked. Without it the list has all the room.
    let open: Bool
    let close: () -> Void
    @ViewBuilder let main: Main
    @ViewBuilder let detail: Detail
    @Environment(\.room) private var room
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        HStack(spacing: 0) {
            main.frame(maxWidth: .infinity)
            if room.kind == .wide, open {
                HStack(spacing: 0) {
                    Rectangle().fill(theme.divider).frame(width: 1).ignoresSafeArea()
                    detail.environment(\.column, Column(close: close))
                }
                .frame(width: room.detail)
                .transition(Moves.from(.trailing, calm))
            }
        }
        .animation(Moves.change(calm), value: open)
    }
}

/// On a phone from the bottom, as high as `detents` say; otherwise a card in the middle.
private struct SheetSize: ViewModifier {
    let detents: Set<PresentationDetent>?
    @State private var pulled = PresentationDetent.medium

    /// With one height there is nothing to pull: it is as high as its content is now.
    private var height: Binding<PresentationDetent> {
        Binding { detents.flatMap { $0.count == 1 ? $0.first : nil } ?? pulled } set: { pulled = $0 }
    }

    func body(content: Content) -> some View {
        if let detents {
            if #available(iOS 26, *) {
                // Its corners follow those of the display; isim doesn't do that.
                #if ISIM
                content.presentationDetents(detents, selection: height).presentationDragIndicator(.visible).presentationCornerRadius(Look.sheet)
                #else
                content.presentationDetents(detents, selection: height).presentationDragIndicator(.visible)
                #endif
            } else {
                content.presentationDetents(detents, selection: height).presentationDragIndicator(.visible).presentationCornerRadius(Look.sheet)
            }
        } else if #available(iOS 18, *) {
            #if ISIM
            content.presentationSizing(.form)
            #else
            content.presentationSizing(.form.fitted(horizontal: false, vertical: true))
            #endif
        } else {
            content
        }
    }
}

/// A question before something that can't be taken back.
struct Confirmation: Identifiable {
    let id = UUID()
    var title: String
    var text: String?
    /// What the button does, as a verb: "Delete 3 files".
    var button: String
    var danger = true
    /// Something to decide along with it: "Delete the files too".
    var option: (title: String, on: Bool)?
    /// `option` as the user left it.
    var action: (Bool) async -> Void
}

private struct ConfirmPanel: View {
    let ask: Confirmation
    @State private var on: Bool
    @Environment(\.theme) private var theme
    @Environment(\.dismiss) private var dismiss

    init(ask: Confirmation) {
        self.ask = ask
        _on = State(initialValue: ask.option?.on ?? false)
    }

    var body: some View {
        Panel(ask.title) {
            if let text = ask.text { Text(text).type(.body).foregroundStyle(theme.text2) }
            if let option = ask.option {
                Toggle(isOn: $on) { Text(option.title).type(.body) }.toggleStyle(.prism)
            }
        } footer: {
            VStack(spacing: 8) {
                ActionButton(ask.button, kind: ask.danger ? .danger : .primary, wide: true) {
                    await ask.action(on)
                    dismiss.forSure()
                }
                ActionButton(t("Cancel"), kind: .ghost, wide: true) { dismiss.forSure() }
            }
        }
    }
}

extension View {
    /// Asks when `ask` is set; it is nil again when the question is over.
    func confirmation(_ ask: Binding<Confirmation?>) -> some View {
        sheet(item: ask) { ConfirmPanel(ask: $0) }
    }
}
