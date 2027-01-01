import PrismCore
import PrismShared
import SwiftUI

/// What a download of some size means on the connection the phone has now. Said before the tap on
/// "Download", so nothing is asked after it.
nonisolated enum MobileNeed: Equatable, Sendable {
    case nothing
    /// It is big, or nobody knows how big, and would go over mobile data.
    case overMobile
    /// It wouldn't start without Wi-Fi: Settings keep torrents or everything to it. `can`: the user
    /// may still choose mobile data for this one.
    case waitsForWifi(can: Bool)
}

/// What was tapped under it.
nonisolated enum MobileAnswer: Equatable, Sendable {
    /// Nothing was said and nothing chosen.
    case unsaid
    case over, wait
}

extension PrismStore {
    /// Costs nothing, so it is asked again with every change of the size or the connection.
    func mobileNeed(_ size: UInt64?, torrent: Bool = false) -> MobileNeed {
        // Read so that the panel is drawn again when they change.
        _ = (link, settings?.mobile.network)
        guard let core else { return .nothing }
        return switch core.mobileDataFor(size: size, torrent: torrent) {
        case .nothing: .nothing
        case .overMobile: .overMobile
        case .waitsForWifi: .waitsForWifi(can: core.mobileDataPossible())
        }
    }
}

/// One quiet line over the button: how much of the mobile data it takes. That it waits for Wi-Fi says the
/// button itself.
struct MobileLine: View {
    let need: MobileNeed
    let size: UInt64?
    @Environment(\.theme) private var theme

    var body: some View {
        if need == .overMobile {
            HStack(spacing: 8) {
                Icon("cellular", size: 18)
                Text(size.flatMap { $0 > 0 ? t("{size} of mobile data", ["size": Format.bytes($0)]) : nil } ?? t("Unknown size, over mobile data")).type(.label, digits: true, top: 23)
            }
            .foregroundStyle(theme.text2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .combine)
        }
    }
}

/// The button "Download", on mobile data with its other choice under it.
struct MobileButtons: View {
    let title: String
    var icon = "download"
    let need: MobileNeed
    var size: UInt64?
    let go: (MobileAnswer) async -> Void

    var body: some View {
        VStack(spacing: 10) {
            MobileLine(need: need, size: size)
            switch need {
            case .nothing: ActionButton(title, icon: icon, wide: true) { await go(.unsaid) }.accessibilityIdentifier("add.download")
            case .overMobile: ActionButton(t("Download over mobile data"), icon: "download", wide: true) { await go(.over) }.accessibilityIdentifier("add.download")
            case .waitsForWifi: ActionButton(t("Wait for Wi-Fi"), icon: "wifi", wide: true) { await go(.wait) }.accessibilityIdentifier("add.download")
            }
            switch need {
            case .nothing: EmptyView()
            case .overMobile: ActionButton(t("Wait for Wi-Fi"), icon: "wifi", kind: .secondary, wide: true) { await go(.wait) }.accessibilityIdentifier("add.wait")
            case .waitsForWifi(false): EmptyView()
            case .waitsForWifi: ActionButton(t("Download over mobile data"), icon: "cellular", kind: .secondary, wide: true) { await go(.over) }.accessibilityIdentifier("add.over")
            }
        }
    }
}
