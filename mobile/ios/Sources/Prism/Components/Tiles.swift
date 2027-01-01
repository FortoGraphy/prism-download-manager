import PrismCore
import PrismShared
import SwiftUI

/// A few things that can be done, beside each other: an icon with its word under it.
struct DeedTiles<Content: View>: View {
    @ViewBuilder let content: Content
    @Environment(\.dynamicTypeSize) private var letters

    var body: some View {
        if letters.isAccessibilitySize { VStack(spacing: 8) { content } } else { HStack(alignment: .top, spacing: 8) { content } }
    }
}

struct DeedTile: View {
    let title: String
    let icon: String
    var danger = false
    let action: () async -> Void

    init(_ title: String, icon: String, danger: Bool = false, action: @escaping () async -> Void) {
        self.title = title
        self.icon = icon
        self.danger = danger
        self.action = action
    }

    var body: some View {
        OnceButton(action: action) { busy in DeedFace(title: title, icon: icon, danger: danger, busy: busy) }.accessibilityLabel(title)
    }
}

/// The look of `DeedTile`, also for a `ShareLink` or a menu.
struct DeedFace: View {
    let title: String
    let icon: String
    var danger = false
    var busy = false
    @Environment(\.theme) private var theme
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        VStack(spacing: 6) {
            if busy { ProgressView().controlSize(.small).frame(height: 22) } else { Icon(icon, size: 22, grows: false) }
            Text(title).type(.tiny, most: 1.4).lineLimit(1).minimumScaleFactor(0.8)
        }
        .foregroundStyle(danger ? theme.danger : theme.text)
        .frame(maxWidth: .infinity, minHeight: 66)
        .padding(.horizontal, 4)
        .background(theme.well, in: RoundedRectangle(cornerRadius: Look.inner + 2, style: .continuous))
        .opacity(enabled ? 1 : 0.4)
        .contentShape(Rectangle())
    }
}
