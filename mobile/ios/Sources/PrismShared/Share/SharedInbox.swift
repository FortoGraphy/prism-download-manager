import Foundation

/// Something shared into Prism that the app hasn't taken yet.
public struct SharedEntry: Codable, Sendable, Identifiable, Equatable {
    public var id = UUID().uuidString
    /// Text or a link as it was shared.
    public var text = ""
    public var title: String?
    /// A shared file (a .torrent, a list of links), by its name in the inbox.
    public var file: String?
    public var added = Date()
    public var fetch: Fetch?

    /// The system downloads the file because the app couldn't be opened.
    public struct Fetch: Codable, Sendable, Equatable {
        public enum State: String, Codable, Sendable { case running, done, failed }
        public var url: String
        public var state: State
        /// By its name in the inbox, once it is done.
        public var file: String?
        /// The server's name for the file.
        public var name: String?
    }

    public init(text: String = "", title: String? = nil, file: String? = nil) {
        self.text = text
        self.title = title
        self.file = file
    }
}

/// What was shared, one small file each, so two processes can't break each other's writes.
public struct SharedInbox: Sendable {
    public let folder: URL

    /// nil without an App Group.
    public static let shared: SharedInbox? = AppGroup.url.map { SharedInbox(folder: $0.appendingPathComponent("Inbox", isDirectory: true)) }

    public init(folder: URL) { self.folder = folder }

    public var files: URL { folder.appendingPathComponent("Files", isDirectory: true) }

    private func path(_ id: String) -> URL { folder.appendingPathComponent(id + ".json") }

    public func save(_ entry: SharedEntry) throws {
        try FileManager.default.createDirectory(at: files, withIntermediateDirectories: true)
        // iOS keeps app files readable after the first unlock, so a background download can finish.
        try JSONEncoder().encode(entry).write(to: path(entry.id), options: .atomic)
        Self.changed()
    }

    public func entry(_ id: String) -> SharedEntry? {
        (try? Data(contentsOf: path(id))).flatMap { try? JSONDecoder().decode(SharedEntry.self, from: $0) }
    }

    /// The oldest first.
    public func all() -> [SharedEntry] {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []
        return names.filter { $0.hasSuffix(".json") }
            .compactMap { entry(String($0.dropLast(5))) }
            .sorted { $0.added < $1.added }
    }

    public func remove(_ id: String) {
        if let e = entry(id) {
            for name in [e.file, e.fetch?.file].compactMap(\.self) { try? FileManager.default.removeItem(at: url(name)) }
        }
        try? FileManager.default.removeItem(at: path(id))
    }

    /// Deletes files no entry has: the extension was ended between the file and its entry. `before`:
    /// younger ones may be waiting for it.
    public func sweep(before: Date = Date(timeIntervalSinceNow: -24 * 3600)) {
        let found = (try? FileManager.default.contentsOfDirectory(at: files, includingPropertiesForKeys: [.attributeModificationDateKey])) ?? []
        guard !found.isEmpty else { return }
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder.path).filter { $0.hasSuffix(".json") }) ?? []
        let entries = all()
        // One that can't be read now may have a file.
        guard entries.count == names.count else { return }
        let used = Set(entries.flatMap { [$0.file, $0.fetch?.file] }.compactMap(\.self))
        for f in found where !used.contains(f.lastPathComponent) {
            // The time it came here; moving a file keeps the time it was written.
            if let came = try? f.resourceValues(forKeys: [.attributeModificationDateKey]).attributeModificationDate, came < before {
                try? FileManager.default.removeItem(at: f)
            }
        }
    }

    public func url(_ file: String) -> URL { files.appendingPathComponent((file as NSString).lastPathComponent) }

    /// Copies a shared file into the inbox and returns its name there.
    public func take(_ source: URL, name: String? = nil, move: Bool = false) throws -> String {
        try FileManager.default.createDirectory(at: files, withIntermediateDirectories: true)
        let ext = ((name ?? source.lastPathComponent) as NSString).pathExtension
        let own = UUID().uuidString + (ext.isEmpty ? "" : "." + ext)
        if move {
            try FileManager.default.moveItem(at: source, to: url(own))
        } else {
            try FileManager.default.copyItem(at: source, to: url(own))
        }
        return own
    }

    /// The name of a shared file with its ending, which apps like to leave out.
    public static func name(_ name: String, ext: String, torrent: Bool) -> String {
        let has = (name as NSString).pathExtension.lowercased()
        if torrent {
            if has == "torrent" { return name }
            // "public.data" is what the system calls a type it doesn't know.
            return (has == "data" ? (name as NSString).deletingPathExtension : name) + ".torrent"
        }
        return ext.isEmpty || has == ext.lowercased() ? name : name + "." + ext
    }

    /// A torrent by what is in it: a dictionary with "info". The keys before it are short.
    public static func isTorrent(_ url: URL) -> Bool {
        guard let file = try? FileHandle(forReadingFrom: url) else { return false }
        defer { try? file.close() }
        guard let head = try? file.read(upToCount: 256 << 10), head.count > 2, head[0] == UInt8(ascii: "d"),
              (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(head[1])
        else { return false }
        return String(decoding: head, as: UTF8.self).contains("4:infod")
    }

    // ----- news between the processes

    private static var signal: CFString? { AppGroup.id.map { ($0 + ".inbox") as CFString } }

    /// Tells a running app that something new is there.
    static func changed() {
        guard let name = signal else { return }
        CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(name), nil, nil, true)
    }

    private static let handler = Locked<(@Sendable () -> Void)?>(nil)

    /// `body` runs whenever an extension saved something.
    public static func watch(_ body: @escaping @Sendable () -> Void) {
        guard let name = signal else { return }
        let first = handler.withLock { h in
            defer { h = body }
            return h == nil
        }
        guard first else { return }
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDarwinNotifyCenter(), nil,
            { _, _, _, _, _ in SharedInbox.handler.withLock { $0 }?() },
            name, nil, .deliverImmediately
        )
    }
}

/// What the extensions need to know from the settings. The app writes it, they only read it.
public struct SharedPrefs: Codable, Sendable, Equatable {
    public var language = ""
    /// "system", "dark", "light".
    public var theme = "system"
    public var accent = "prism"
    public var customAccent = ""
    public var scale = 1.0
    public var reduceMotion = false
    /// Mobile data may be used without asking.
    public var mobileData = false
    public var hideNames = false
    /// "Notifications" in Settings.
    public var notifications = true

    public init() {}

    /// Written by an older Prism it lacks what is new; the rest of it still counts.
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        func read<T: Decodable>(_ key: CodingKeys, _ own: inout T) { if let v = try? c.decodeIfPresent(T.self, forKey: key) { own = v } }
        read(.language, &language)
        read(.theme, &theme)
        read(.accent, &accent)
        read(.customAccent, &customAccent)
        read(.scale, &scale)
        read(.reduceMotion, &reduceMotion)
        read(.mobileData, &mobileData)
        read(.hideNames, &hideNames)
        read(.notifications, &notifications)
    }

    private static var url: URL? { AppGroup.url?.appendingPathComponent("extension.json") }

    public static func load() -> SharedPrefs {
        guard let url, let data = try? Data(contentsOf: url) else { return SharedPrefs() }
        return (try? JSONDecoder().decode(SharedPrefs.self, from: data)) ?? SharedPrefs()
    }

    public func save() {
        guard let url = Self.url, self != Self.load(), let data = try? JSONEncoder().encode(self) else { return }
        try? data.write(to: url, options: .atomic)
    }

    public func theme(systemDark: Bool) -> Theme {
        Theme(dark: theme == "system" ? systemDark : theme == "dark", accent: accent, customAccent: customAccent, scale: scale)
    }
}
