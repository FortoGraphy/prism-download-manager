import PrismCore
import PrismShared
import SwiftUI

// The core and SwiftUI use some of the same words. In this app `Text`, `Section` and `Group` are
// SwiftUI's, `Theme` is the look from PrismShared; the core's go by other names.

typealias Core = PrismCore.Prism
typealias CoreText = PrismCore.Text
typealias ThemeChoice = PrismCore.Theme
typealias MotionChoice = PrismCore.Motion
typealias SettingsSection = PrismCore.Section
typealias SettingsGroup = PrismCore.Group
typealias SettingsRow = PrismCore.Row
typealias BatchLink = PrismCore.Link
typealias Category = PrismCore.Category
typealias Progress = PrismCore.Progress

typealias Link = SwiftUI.Link
typealias Text = SwiftUI.Text
typealias Section = SwiftUI.Section
typealias Group = SwiftUI.Group
typealias Theme = PrismShared.Theme

/// A text from the core in the user's language.
nonisolated func t(_ text: CoreText) -> String {
    var out = t(key: text.key, ["count": text.count.map(String.init) ?? "0"])
    guard out.contains("{") else { return out }
    // One pass over the text, so a file named "{size}" stays what it is.
    var filled = ""
    // The core writes a size the English way ("1.5 GB") and gives its bytes too: Prism writes every size alike.
    let size = text.args["sizeBytes"].flatMap { UInt64($0) }.map { Format.bytes($0) }
    while let open = out.firstIndex(of: "{"), let close = out[open...].firstIndex(of: "}") {
        let name = String(out[out.index(after: open)..<close])
        filled += out[..<open]
        filled += (name == "size" ? size : nil) ?? text.args[name] ?? String(out[open...close])
        out = String(out[out.index(after: close)...])
    }
    return filled + out
}
