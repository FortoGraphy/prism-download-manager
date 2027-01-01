import Foundation

/// The folder the app and its extensions share.
///
/// The group's name changes when somebody else signs the app: AltStore and SideStore add the
/// team at its end, xtool puts a prefix in, Sideloadly can use another name altogether. So the
/// name is read from what the app was signed with, never written in the code.
public enum AppGroup {
    /// The group this build may really use, or nil: then the Share extension can't hand anything
    /// over and must say so.
    public static let id: String? = {
        for id in candidates() where folder(of: id) != nil { return id }
        return nil
    }()

    public static let url: URL? = id.flatMap(folder)

    private static func folder(of id: String) -> URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: id)
    }

    /// Where the names were looked for and what was there, for Diagnostics.
    public static var report: String {
        "used: \(id ?? "none"); offered: \(candidates().joined(separator: ", "))"
    }

    static func candidates() -> [String] {
        var out: [String] = []
        func add(_ list: [String]) {
            // The app may have been given groups of other apps of the same team.
            for id in list.sorted(by: { own($0) && !own($1) }) where !out.contains(id) { out.append(id) }
        }
        if let profile = try? Data(contentsOf: AppFiles.app.bundleURL.appendingPathComponent("embedded.mobileprovision")) {
            add(Provision.groups(profile: profile))
        }
        add(AppFiles.app.object(forInfoDictionaryKey: "ALTAppGroups") as? [String] ?? [])
        if let exe = Bundle.main.executableURL { add(Provision.groups(executable: exe)) }
        add(["group." + AppFiles.bundleID, "group.app.prism.mobile"])
        return out
    }

    private static func own(_ id: String) -> Bool { id.contains("prism") }
}

/// Reads entitlements the way they are stored on disk.
enum Provision {
    private static let key = "com.apple.security.application-groups"

    /// `embedded.mobileprovision`: a signed envelope with a property list inside.
    static func groups(profile: Data) -> [String] {
        guard let start = profile.firstRange(of: Data("<?xml".utf8)),
              let end = profile[start.lowerBound...].firstRange(of: Data("</plist>".utf8)),
              let plist = parse(profile[start.lowerBound..<end.upperBound])
        else { return [] }
        return (plist["Entitlements"] as? [String: Any]).map(list) ?? []
    }

    /// The entitlements in the program's own signature.
    static func groups(executable: URL) -> [String] {
        guard let data = try? Data(contentsOf: executable, options: .mappedIfSafe),
              let blob = signature(in: data),
              // A "super blob": a count, then (type, offset) pairs. All numbers are big-endian.
              blob.big32(0) == 0xfade_0cc0, let count = blob.big32(8), count < 64
        else { return [] }
        for i in 0..<Int(count) {
            guard let at = blob.big32(12 + i * 8 + 4).map(Int.init) else { continue }
            guard blob.big32(at) == 0xfade_7171, let length = blob.big32(at + 4).map(Int.init), length > 8 else { continue }
            let from = blob.startIndex + at
            guard from + length <= blob.endIndex, let plist = parse(blob[(from + 8)..<(from + length)]) else { continue }
            return list(plist)
        }
        return []
    }

    private static func parse(_ data: Data) -> [String: Any]? {
        (try? PropertyListSerialization.propertyList(from: Data(data), format: nil)) as? [String: Any]
    }

    private static func list(_ entitlements: [String: Any]) -> [String] {
        entitlements[key] as? [String] ?? (entitlements[key] as? String).map { [$0] } ?? []
    }

    /// The part LC_CODE_SIGNATURE of a 64-bit Mach-O points to. Every read checks its bounds.
    private static func signature(in data: Data) -> Data? {
        var base = 0
        // A program for several processors: take the first part that is 64-bit.
        if data.big32(0) == 0xcafe_babe {
            guard let n = data.big32(4), n < 16 else { return nil }
            guard let at = (0..<Int(n)).lazy.compactMap({ data.big32(8 + $0 * 20 + 8).map(Int.init) })
                .first(where: { data.little32($0) == 0xfeed_facf }) else { return nil }
            base = at
        }
        guard data.little32(base) == 0xfeed_facf, let commands = data.little32(base + 16), commands < 1024 else { return nil }
        var at = base + 32
        for _ in 0..<commands {
            guard let kind = data.little32(at), let size = data.little32(at + 4), size >= 8 else { return nil }
            if kind == 0x1d {
                guard let offset = data.little32(at + 8), let length = data.little32(at + 12) else { return nil }
                let from = data.startIndex + base + Int(offset)
                guard from + Int(length) <= data.endIndex else { return nil }
                return data[from..<(from + Int(length))]
            }
            at += Int(size)
        }
        return nil
    }
}

extension Data {
    fileprivate func little32(_ at: Int) -> UInt32? { big32(at)?.byteSwapped }

    fileprivate func big32(_ at: Int) -> UInt32? {
        let from = startIndex + at
        guard at >= 0, from + 4 <= endIndex else { return nil }
        return self[from..<(from + 4)].reduce(0) { $0 << 8 | UInt32($1) }
    }
}
