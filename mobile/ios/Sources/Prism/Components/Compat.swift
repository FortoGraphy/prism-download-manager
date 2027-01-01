import SwiftUI

// Small things isim (the simulator in WSL) doesn't know. The app for a phone always takes the
// first branch.

extension View {
    /// The text can be selected and copied.
    func selectable() -> some View {
        #if !ISIM
        textSelection(.enabled)
        #else
        self
        #endif
    }

    /// Doesn't move or shrink for the keyboard. In isim this would also ignore the home indicator.
    func stillUnderKeyboard() -> some View {
        #if !ISIM
        ignoresSafeArea(.keyboard, edges: .bottom)
        #else
        self
        #endif
    }

    /// A navigation stack reaches to the edges of the window by itself; isim needs to be told.
    func stackToEdges() -> some View {
        #if !ISIM
        self
        #else
        ignoresSafeArea(.container, edges: .vertical)
        #endif
    }

    /// For the background of a screen in a navigation stack. `ignoresSafeArea` is enough on a
    /// phone; isim keeps the screen between the bars and paints its own grey behind them.
    func underBars() -> some View {
        #if !ISIM
        self
        #else
        let bars = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first?.windows.first?.safeAreaInsets ?? .zero
        return padding(.top, -bars.top - 100).padding(.bottom, -bars.bottom)
        #endif
    }

    /// The bar of a pushed page has no surface of its own: glass on iOS 26, and the system's blur
    /// under it after scrolling on older ones; `solid` when glass is off. isim paints it white.
    @ViewBuilder func clearBar(solid: Color?) -> some View {
        #if !ISIM
        if let solid { toolbarBackground(solid, for: .navigationBar) } else { self }
        #else
        toolbarBackground(.hidden, for: .navigationBar)
        #endif
    }

    /// A background that goes on to the edge of the screen. isim keeps it between the bars.
    func toEdge(_ edge: Edge) -> some View {
        #if !ISIM
        ignoresSafeArea(edges: edge == .top ? .top : .bottom)
        #else
        padding(edge == .top ? .top : .bottom, -62)
        #endif
    }

    /// Something of Prism's own at the beginning of the system's bar, without the glass iOS 26 puts
    /// around everything there.
    @ViewBuilder func leadingInBar(_ on: Bool, @ViewBuilder _ item: @escaping () -> some View) -> some View {
        #if !ISIM
        if #available(iOS 26, *) {
            toolbar { if on { ToolbarItem(placement: .topBarLeading) { item() }.sharedBackgroundVisibility(.hidden) } }
        } else {
            toolbar { if on { ToolbarItem(placement: .topBarLeading) { item() } } }
        }
        #else
        toolbar { if on { ToolbarItem(placement: .topBarLeading) { item() } } }
        #endif
    }

    /// isim lays a sheet out to the edge of the screen, under the home indicator.
    func aboveHomeIndicator() -> some View {
        #if !ISIM
        self
        #else
        padding(.bottom, 20)
        #endif
    }

    /// Large text doesn't fit into a bar; holding the button shows it big, as in the system's bars.
    func shownLarge(_ title: String, icon: String) -> some View {
        #if !ISIM
        accessibilityShowsLargeContentViewer { Label { Text(title) } icon: { Image(glyph: icon, side: 30) } }
        #else
        self
        #endif
    }
}
