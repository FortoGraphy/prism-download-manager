import AppKit
import Foundation

typealias Object = [String: Any]

struct ResultMessage {
    let ok: Bool
    let message: String
    var dictionary: Object { ["ok": ok, "message": message] }
    static func success(_ text: String) -> Self { Self(ok: true, message: text) }
    static func failure(_ text: String) -> Self { Self(ok: false, message: text) }
}

enum BridgeError: Error {
    case missing, unavailable, invalidReply, timeout
}

struct PrismHost {
    // Resolve the signed host relative to this specific extension, including when
    // the user moves Prism or has a second build in another Applications folder.
    static func containingApp(of bundle: URL) -> URL {
        // Prism.app/Contents/PlugIns/PrismSafari.appex
        bundle.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    }
    static let app = containingApp(of: Bundle.main.bundleURL)
    static let helper = app.appendingPathComponent("Contents/MacOS/prism-native-host")
    static let installed = Bundle(url: app)?.bundleIdentifier == "dev.prism.manager"
        && FileManager.default.isExecutableFile(atPath: helper.path)

    // Sandbox HOME is the extension container. The helper needs its standard per-user
    // data directory. The only extra file grant is for the connection file.
    static let dataDirectory: String? = {
        guard let home = getpwuid(getuid())?.pointee.pw_dir else { return nil }
        return String(cString: home) + "/Library/Application Support/Prism"
    }()

    static func frame(_ packet: Object) throws -> Data {
        let body = try JSONSerialization.data(withJSONObject: packet)
        guard body.count < 1_048_576 else { throw BridgeError.invalidReply }
        var length = UInt32(body.count)
        var packet = Data(bytes: &length, count: 4)
        packet.append(body)
        return packet
    }

    static func decode(_ bytes: Data, id: String) throws -> Object {
        guard bytes.count > 4, bytes.count < 1_048_580 else { throw BridgeError.invalidReply }
        var size: UInt32 = 0
        _ = withUnsafeMutableBytes(of: &size) { bytes.copyBytes(to: $0, count: 4) }
        guard Int(size) == bytes.count - 4,
              let result = try JSONSerialization.jsonObject(with: bytes.dropFirst(4)) as? Object,
              result["id"] as? String == id, result["ok"] is Bool else { throw BridgeError.invalidReply }
        return result
    }

    // The installed helper performs Prism's challenge/response and authenticated
    // loopback request. No token, raw response or command line ever reaches JavaScript.
    static func exchange(_ message: Object) throws -> Object {
        guard installed, let directory = dataDirectory else { throw BridgeError.missing }
        let id = UUID().uuidString
        var packet = message
        packet["id"] = id
        packet["noLaunch"] = true // Launch the GUI normally via Launch Services, outside this sandbox.
        let bytes = try frame(packet)
        let process = Process()
        process.executableURL = helper
        process.environment = ["PRISM_DATA_DIR": directory, "PATH": "/usr/bin:/bin"]
        let input = Pipe(), output = Pipe()
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        try process.run()
        let timeout = DispatchWorkItem { if process.isRunning { process.terminate() } }
        DispatchQueue.global().asyncAfter(deadline: .now() + 23, execute: timeout)
        defer {
            timeout.cancel()
            try? input.fileHandleForWriting.close()
            try? output.fileHandleForReading.close()
        }
        try input.fileHandleForWriting.write(contentsOf: bytes)
        try input.fileHandleForWriting.close()
        var answer = Data()
        while let chunk = try output.fileHandleForReading.read(upToCount: 65536), !chunk.isEmpty {
            if answer.count + chunk.count >= 1_048_580 {
                if process.isRunning { process.terminate() }
                throw BridgeError.invalidReply
            }
            answer.append(chunk)
        }
        process.waitUntilExit()
        guard process.terminationStatus == 0 else { throw BridgeError.unavailable }
        return try decode(answer, id: id)
    }

    static func launch() throws {
        guard installed else { throw BridgeError.missing }
        let config = NSWorkspace.OpenConfiguration()
        config.activates = false
        config.addsToRecentItems = false
        config.allowsRunningApplicationSubstitution = false
        NSWorkspace.shared.openApplication(at: app, configuration: config, completionHandler: nil)
    }
}

struct SafariBridge {
    var request: (Object) throws -> Object = PrismHost.exchange
    var launch: () throws -> Void = PrismHost.launch
    var now: () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000) }

    static func webURL(_ input: Any?) -> URL? {
        guard let raw = (input as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              raw.utf8.count <= 32768, !raw.contains("\\"),
              raw.rangeOfCharacter(from: .controlCharacters) == nil,
              var parts = URLComponents(string: raw),
              let scheme = parts.scheme?.lowercased(), ["http", "https"].contains(scheme),
              let host = parts.host, !host.isEmpty, parts.user == nil, parts.password == nil,
              !host.contains("%"), !host.contains(" "),
              (1...65535).contains(parts.port ?? 80) else { return nil }
        parts.fragment = nil
        return parts.url
    }

    // Match Prism's case-insensitive * and ? patterns without treating input as a regex.
    static func glob(_ address: String, _ pattern: String) -> Bool {
        let allowed = pattern.lowercased().replacingOccurrences(of: "[", with: "\\[")
        return fnmatch(allowed, address.lowercased(), 0) == 0
    }
    static func excluded(_ url: URL, by entries: [String]) -> Bool {
        let host = url.host?.lowercased() ?? ""
        return entries.contains { entry in
            var p = entry.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if p.isEmpty { return false }
            if p.contains("/") {
                if !p.contains("://") { p = "*://" + p }
                return glob(url.absoluteString, p.hasSuffix("*") ? p : p + "*")
            }
            if p.hasPrefix("*.") { p = String(p.dropFirst(2)) }
            return p.contains("*") || p.contains("?") ? glob(host, p)
                : (host == p || host.hasSuffix("." + p))
        }
    }

    static func permitsCapture(_ settings: Object, target: URL, page: URL) -> Bool {
        guard settings["captureEnabled"] as? Bool == true,
              !(settings["holdToCapture"] as? Bool == true && settings["bypassKey"] as? String != "none"),
              let exclusions = settings["excludedSites"] as? [String],
              !excluded(target, by: exclusions), !excluded(page, by: exclusions) else { return false }
        let ext = target.pathExtension
        if ext.isEmpty { return true } // explicit HTML download link without a suffix
        guard let patterns = settings["extensions"] as? [String] else { return false }
        return patterns.contains { glob(ext, $0) }
    }

    // This method blocks on pipes. The extension and app always invoke it off the UI thread.
    func handle(_ incoming: Object) -> ResultMessage {
        do {
            if incoming["action"] as? String == "status" {
                let pong = try request(["type": "ping"])
                guard pong["ok"] as? Bool == true else { return .failure("Open Prism to connect.") }
                let version = (pong["app"] as? Object)?["version"] as? String ?? ""
                return .success("Prism \(version) connected")
            }
            guard incoming["action"] as? String == "download",
                  let source = incoming["source"] as? String,
                  ["popup", "contextMenu", "capture"].contains(source),
                  let url = Self.webURL(incoming["url"]) else {
                return .failure("Choose a direct HTTP or HTTPS link without a username or password.")
            }
            let capture = source == "capture"
            let page = Self.webURL(incoming["pageUrl"])
            if capture && (!(incoming["deadline"] is NSNumber) ||
                incoming["incognito"] as? Bool != false || page == nil) {
                return .failure("This link stays in Safari.")
            }
            let deadline = min(now() + 20000, (incoming["deadline"] as? NSNumber)?.int64Value ?? (now() + 20000))
            guard deadline > now() else { throw BridgeError.timeout }
            let check: Object = capture ? ["type": "hello", "browser": "safari", "protocol": 1] : ["type": "ping"]
            var response = try request(check)
            if (response["error"] as? Object)?["code"] as? String == "app_not_running" {
                try launch()
                for _ in 0..<32 {
                    if now() + 350 >= deadline { throw BridgeError.timeout }
                    Thread.sleep(forTimeInterval: 0.25)
                    response = try request(check)
                    if response["ok"] as? Bool == true { break }
                }
            }
            guard response["ok"] as? Bool == true else { throw BridgeError.unavailable }
            if capture {
                guard let page,
                      let settings = response["settings"] as? Object,
                      Self.permitsCapture(settings, target: url, page: page)
                else { return .failure("This link stays in Safari.") }
            }
            guard now() + 200 < deadline else { throw BridgeError.timeout }
            // Rebuild the request from an allowlist. No arbitrary commands, cookies,
            // credentials, page address, headers or destination filenames pass through.
            let payload: Object = [
                "type": "download", "url": url.absoluteString, "source": source,
                "method": "GET", "incognito": incoming["incognito"] as? Bool ?? false,
                "deadline": deadline
            ]
            let reply = try request(payload)
            if reply["ok"] as? Bool == true && reply["accepted"] as? Bool == true {
                return .success("Sent to Prism")
            }
            return .failure("Prism declined this link. Try downloading it in Safari.")
        } catch BridgeError.missing {
            return .failure("The Prism helper is missing. Reinstall Prism with Safari support.")
        } catch BridgeError.timeout {
            return .failure("The request expired. Try again.")
        } catch {
            return .failure("Couldn’t reach Prism. Open Prism and try again.")
        }
    }
}
