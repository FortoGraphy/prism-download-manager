import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The accent: Prism's six, those the user has saved, and any other colour.
struct AccentRow: View {
    let row: SettingsRow
    let values: Values
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.self) private var env
    /// The colour being picked; written once the finger stops for a moment.
    @State private var picking: Color?

    private static let names = [
        "prism": "Prism", "cyan": tk("Cyan"), "emerald": tk("Emerald"), "amber": tk("Amber"), "rose": tk("Rose"), "graphite": tk("Graphite"),
    ]
    private static let most = 8

    private var accent: String { values.text("appearance.accent") }
    private var custom: String { values.text("appearance.customAccent") }
    private var saved: [String] { values.texts("appearance.savedColors") }

    var body: some View {
        let own = accent == "custom" && RGBA(hex: custom) != nil
        VStack(alignment: .leading, spacing: 10) {
            SettingName(title: t(key: row.title), hint: row.said)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 48), spacing: 4)], alignment: .leading, spacing: 6) {
                ForEach(AccentColors.presets, id: \.self) { name in
                    swatch(AccentColors.named(name, dark: theme.dark).solid.color, on: accent == name, name: t(key: Self.names[name] ?? name)) { set("appearance.accent", .text(name)) }
                }
                ForEach(saved, id: \.self) { hex in
                    swatch(RGBA(hex: hex)?.color ?? theme.text3, on: own && custom == hex, name: hex.uppercased()) { use(hex) }
                        .contextMenu { MenuItem(t("Remove colour"), icon: "trash", role: .destructive) { keep(saved.filter { $0 != hex }) } }
                        .accessibilityAction(named: Text(t("Remove colour"))) { keep(saved.filter { $0 != hex }) }
                }
            }
            HStack(spacing: 10) {
                ColorPicker(selection: Binding { picking ?? RGBA(hex: custom)?.color ?? theme.solid } set: { picking = $0 }, supportsOpacity: false) {
                    Text(t("Your own colour")).type(.body)
                }
                .frame(minHeight: 44)
            }
            if own {
                HStack(spacing: 8) {
                    Text(custom.uppercased()).type(.mono).foregroundStyle(theme.text2).frame(maxWidth: .infinity, alignment: .leading)
                    if saved.contains(custom) {
                        ActionButton(t("Remove colour"), icon: "trash", kind: .ghost, small: true) { keep(saved.filter { $0 != custom }) }
                    } else {
                        ActionButton(t("Save colour"), icon: "plus", kind: .ghost, small: true) { keep(Array((saved + [custom]).suffix(Self.most))) }
                    }
                }
            }
        }
        .padding(.vertical, 4)
        .task(id: picking) {
            guard let picking else { return }
            let hex = Self.hex(picking, env)
            try? await Task.sleep(for: .milliseconds(150))
            if !Task.isCancelled { use(hex) }
        }
    }

    private func swatch(_ color: Color, on: Bool, name: String, pick: @escaping () -> Void) -> some View {
        Button(action: pick) {
            Circle().fill(color).frame(width: 32, height: 32)
                .padding(4)
                .overlay { if on { Circle().strokeBorder(theme.text, lineWidth: 2) } }
                .frame(maxWidth: .infinity, minHeight: 46)
                .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle())
        .accessibilityLabel(name)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private func use(_ hex: String) {
        // The colour first: with the accent on "custom" and an older colour it would blink.
        set("appearance.customAccent", .text(hex))
        if accent != "custom" { set("appearance.accent", .text("custom")) }
    }

    private func keep(_ all: [String]) { set("appearance.savedColors", .list(all)) }
    private func set(_ path: String, _ value: SettingValue) { SettingsDesk.shared.set(path, value, actions) }

    static func hex(_ color: Color, _ env: EnvironmentValues) -> String {
        let c = color.resolve(in: env)
        return RGBA(Double(c.red), Double(c.green), Double(c.blue)).hex
    }
}
