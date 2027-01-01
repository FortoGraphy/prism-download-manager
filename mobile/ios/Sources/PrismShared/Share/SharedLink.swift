import CryptoKit
import Foundation

/// What was shared, in the address that opens Prism.
///
/// The App Group is the usual way, but whoever signs the app may drop it, or give the app and the
/// extension two different ones. Then only this address gets there. Any app can open an address of
/// Prism, so one that starts a download by itself carries a proof that Prism's own extension wrote it.
public struct SharedLink: Equatable, Sendable {
    /// Of the entry in the inbox, so nothing is taken twice when both ways work.
    public var id: String
    /// Empty when it only fits in the inbox: a file, or a very long text.
    public var text: String
    public var title: String?
    /// Seconds since 1970.
    public var time: Int
    public var proof: String

    public init(id: String, text: String, title: String?, time: Int, proof: String) {
        (self.id, self.text, self.title, self.time, self.proof) = (id, text, title, time, proof)
    }

    /// Written by the extension.
    public init(_ entry: SharedEntry, now: Date = Date(), key: Data? = Self.key) {
        self.init(id: entry.id, text: entry.file == nil && entry.text.utf8.count < 8 << 10 ? entry.text : "", title: entry.title, time: Int(now.timeIntervalSince1970), proof: "")
        proof = key.map(sign) ?? ""
    }

    /// Whether Prism's extension wrote it, and only now.
    public func genuine(now: Date = Date(), key: Data? = Self.key) -> Bool {
        guard let key, !proof.isEmpty, abs(Int(now.timeIntervalSince1970) - time) < 15 * 60 else { return false }
        return HMAC<SHA256>.isValidAuthenticationCode(Data(base64Encoded: proof) ?? Data(), authenticating: body, using: SymmetricKey(data: key))
    }

    private func sign(_ key: Data) -> String {
        Data(HMAC<SHA256>.authenticationCode(for: body, using: SymmetricKey(data: key))).base64EncodedString()
    }

    /// Every part with its length: two different links never give the same bytes.
    private var body: Data {
        Data([id, text, title ?? "", String(time)].map { "\($0.utf8.count):\($0)" }.joined().utf8)
    }

    /// Something the app and its extension both can read and no other app can: the profile this copy
    /// was signed with. A copy without one has no secret, and then the link is only offered.
    public static let key: Data? = {
        guard let profile = try? Data(contentsOf: AppFiles.app.bundleURL.appendingPathComponent("embedded.mobileprovision")), profile.count > 64 else { return nil }
        return Data(SHA256.hash(data: profile))
    }()
}
