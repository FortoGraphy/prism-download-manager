import Foundation
import PrismCore
import PrismShared
import UIKit

/// Where the app keeps things.
///
/// - Data (the list, settings, history) is in Application Support of the app itself, not in the
///   folder shared with the extensions: it stays with an update and with a new signature, also one
///   without an App Group, and iOS ends an app that holds a database lock in a shared folder
///   when it is put to sleep.
/// - Downloads are in Documents, which the Files app shows as "On My iPhone › Prism".
/// - The shared folder holds only what the Share extension saved (`SharedInbox`).
nonisolated enum Folders {
    static let downloads = folder(.documentDirectory)
    static let data = folder(.applicationSupportDirectory).appendingPathComponent("Prism", isDirectory: true)
    static let cache = folder(.cachesDirectory).appendingPathComponent("Prism", isDirectory: true)
    /// Finished pieces from the system until the core has them.
    static let pieces = data.appendingPathComponent("Pieces", isDirectory: true)
    /// Files other apps gave us, until somebody uses them.
    static let shared = cache.appendingPathComponent("Shared", isDirectory: true)

    private static func folder(_ kind: FileManager.SearchPathDirectory) -> URL {
        FileManager.default.urls(for: kind, in: .userDomainMask)[0]
    }

    static func prepare() throws {
        for f in [data, cache, pieces, shared] { try FileManager.default.createDirectory(at: f, withIntermediateDirectories: true) }
        for f in [downloads, data, cache, pieces, shared] { openWhenLocked(f) }
        // Neither the iCloud backup nor one on a computer gets any of it: films can be downloaded again,
        // and with the list and the settings go passwords, tokens and the cookies of unfinished
        // downloads, with the web views sign-ins to sites. Android's app keeps the same out. The mark of
        // a folder counts for all in it, and is lost when the system makes the folder again.
        for f in [downloads, data] + ["Cookies", "WebKit", "HTTPStorages"].map({ folder(.libraryDirectory).appendingPathComponent($0) }) { keepOut(f) }
        sweep(shared)
        if let inbox = SharedInbox.shared {
            inbox.sweep()
            keepOut(inbox.folder)
            openWhenLocked(inbox.folder)
        }
    }

    /// With the phone locked its files can be read and written, once it was unlocked after its start: a
    /// download goes on with the screen off. That is what iOS does by itself, except when the signature says
    /// otherwise, and a signature is not always ours. What is made in the folder later has it from it.
    private static func openWhenLocked(_ folder: URL) {
        let files = FileManager.default, want = FileProtectionType.completeUntilFirstUserAuthentication
        if (try? files.attributesOfItem(atPath: folder.path))?[.protectionKey] as? FileProtectionType == want { return }
        try? files.setAttributes([.protectionKey: want], ofItemAtPath: folder.path)
    }

    static func keepOut(_ folder: URL) {
        var folder = folder
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? folder.setResourceValues(values)
    }

    /// Deletes what an earlier run of Prism left there: its screens are gone, and a torrent that
    /// still waits for an answer comes from the inbox again.
    static func sweep(_ folder: URL) {
        let old = Date(timeIntervalSinceNow: -3600)
        for f in (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.creationDateKey])) ?? [] {
            if let made = try? f.resourceValues(forKeys: [.creationDateKey]).creationDate, made < old { try? FileManager.default.removeItem(at: f) }
        }
    }

    /// A name from another app as one that can be a file's; nil when nothing is left of it.
    static func safe(_ name: String?) -> String? {
        guard let last = name.map({ ($0 as NSString).lastPathComponent }), !["", ".", "..", "/"].contains(last) else { return nil }
        let ext = String((last as NSString).pathExtension.prefix(20))
        var stem = (last as NSString).deletingPathExtension
        // 255 bytes is the most a name can have.
        while stem.utf8.count > 200 { stem.removeLast() }
        return ext.isEmpty ? stem : stem + "." + ext
    }

    /// A copy of a file from another app that stays as long as we need it.
    static func keep(_ url: URL, as name: String? = nil) throws -> URL {
        let open = url.startAccessingSecurityScopedResource()
        defer { if open { url.stopAccessingSecurityScopedResource() } }
        let to = shared.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: to, withIntermediateDirectories: true)
        let copy = to.appendingPathComponent(safe(name) ?? url.lastPathComponent)
        try FileManager.default.copyItem(at: url, to: copy)
        return copy
    }
}

extension StartConfig {
    /// This phone.
    static func here() -> StartConfig {
        let device = UIDevice.current
        return StartConfig(
            dataDir: Folders.data.path, cacheDir: Folders.cache.path, downloadDir: Folders.downloads.path,
            toolsDir: Bundle.main.bundlePath, os: .ios, osVersion: device.systemVersion, deviceModel: Phone.model,
            deviceName: device.name, tablet: device.userInterfaceIdiom == .pad, appVersion: AppFiles.shownVersion,
            // All of them: the core takes the first one it knows.
            locale: Locale.preferredLanguages.joined(separator: ","), appBuild: AppFiles.build
        )
    }
}
