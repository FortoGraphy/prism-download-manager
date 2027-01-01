import PrismShared
import SwiftUI

extension Image {
    /// Prism's icon where only an `Image` fits: menus and swipe buttons.
    init(glyph name: String, side: CGFloat = 20) { self.init(uiImage: Glyph.image(name, side: side)) }
}

/// A line of a menu: `Menu { MenuItem(t("Rename"), icon: "rename") { … } } label: { IconPlate(icon: "more") }`.
struct MenuItem: View {
    let title: String
    let icon: String
    var role: ButtonRole?
    let action: () -> Void

    init(_ title: String, icon: String, role: ButtonRole? = nil, action: @escaping () -> Void) {
        self.title = title
        self.icon = icon
        self.role = role
        self.action = action
    }

    var body: some View {
        Button(role: role, action: action) { Label { Text(title) } icon: { Image(glyph: icon) } }
    }
}

/// A choice in a menu; the chosen one has a tick.
struct MenuChoice: View {
    let title: String
    let on: Bool
    let action: () -> Void

    init(_ title: String, on: Bool, action: @escaping () -> Void) {
        self.title = title
        self.on = on
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            if on { Label { Text(title) } icon: { Image(glyph: "check") } } else { Text(title) }
        }
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}
