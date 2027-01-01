import PrismCore
import PrismShared
import SwiftUI

/// Something that went wrong, as the user should see it: a sentence and the one button that helps.
nonisolated struct Problem: Error, Equatable, Sendable {
    var text: CoreText
    /// The technical reason, for "Details" only.
    var detail: String?
    var fix: Fix

    init(text: CoreText, detail: String? = nil, fix: Fix = .none) {
        self.text = text
        self.detail = detail
        self.fix = fix
    }

    init(_ key: String, detail: String? = nil, fix: Fix = .none) {
        self.init(text: CoreText(key: key, args: [:], count: nil), detail: detail, fix: fix)
    }

    /// Any error. The user stopping something is not an error: nil.
    init?(_ error: any Error) {
        switch error {
        case is CancellationError: return nil
        case let p as Problem: self = p
        case let PrismError.Failed(text, detail, fix): self.init(text: text, detail: detail, fix: fix)
        default: self.init(tk("Something went wrong. Try it again."), detail: String(describing: error), fix: .retry)
        }
    }
}

extension Item {
    /// A proxy is set inside Prism, which the core has no `Fix` for.
    nonisolated var proxyFails: Bool { error?.key == "Prism can't connect through your proxy. Check its address, name and password in Settings › Connection & proxy." }

    /// The button that helps, when it is another one than trying again.
    var help: (title: String, icon: String)? { proxyFails ? Fix.networkSettings.button : fix == .retry ? nil : fix.button }
}

extension Fix {
    /// The button that helps; nil when nothing the user can press does.
    var button: (title: String, icon: String)? {
        switch self {
        case .none: nil
        case .retry: (t("Try again"), "retry")
        case .freeSpace: (t("Free up space"), "hard-drive")
        case .signIn: (t("Sign in"), "lock")
        case .openBrowser: (t("Open in Prism Browser"), "globe")
        case .changeAddress: (t("Change address"), "link")
        case .restart: (t("Download again"), "download-again")
        case .chooseFolder: (t("Choose another folder"), "folder")
        case .chooseQuality: (t("Choose quality"), "video")
        // Apps can open only their own page in the iPhone's Settings. Mobile data and permissions are there.
        case .networkSettings: (t("Open settings"), "settings")
        case .archivePassword: (t("Enter password"), "lock")
        }
    }
}
