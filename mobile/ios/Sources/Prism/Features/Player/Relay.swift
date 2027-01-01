import Foundation
import Network
import PrismCore
import PrismShared

/// A small server only this app can reach, for videos read through the proxy from the settings:
/// the system's player has no proxy of its own. It listens on the loopback address, knows only
/// addresses it was given, and each of its own has a random word nobody else can guess.
nonisolated final class Relay: Sendable {
    private let listener: NWListener
    private let session: URLSession
    private let headers: [String: String]
    private let queue = DispatchQueue(label: "prism.relay")
    private let word = UUID().uuidString
    private let port: UInt16
    private let open = Locked(Open())

    private struct Open {
        var clients: [ObjectIdentifier: Client] = [:]
        /// Requests to the web that run.
        var asking = 0
        var stopped = false
    }

    /// nil `proxy`: straight, for tests.
    static func start(proxy: String?, headers: [String: String]) async throws -> Relay {
        let c = URLSessionConfiguration.ephemeral
        c.httpShouldSetCookies = false
        c.timeoutIntervalForRequest = 30
        c.httpMaximumConnectionsPerHost = 6
        if let proxy {
            #if ISIM
            throw Problem(tk("The proxy from Settings can't be used here."), fix: .none)
            #else
            guard let own = Self.proxy(proxy) else { throw Problem(tk("The proxy from Settings can't be used here."), fix: .none) }
            c.proxyConfigurations = [own]
            #endif
        }
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
        let listener = try NWListener(using: parameters)
        let started = Locked<CheckedContinuation<UInt16, any Error>?>(nil)
        let port: UInt16 = try await withCheckedThrowingContinuation { wait in
            started.withLock { $0 = wait }
            listener.stateUpdateHandler = { state in
                let done: Result<UInt16, any Error>? = switch state {
                case .ready: .success(listener.port?.rawValue ?? 0)
                case .failed(let error): .failure(error)
                case .cancelled: .failure(CancellationError())
                default: nil
                }
                guard let done else { return }
                started.withLock { w in defer { w = nil }; return w }?.resume(with: done)
            }
            listener.newConnectionHandler = { $0.cancel() }
            listener.start(queue: DispatchQueue(label: "prism.relay.start"))
        }
        return Relay(listener: listener, session: URLSession(configuration: c), headers: headers, port: port)
    }

    private init(listener: NWListener, session: URLSession, headers: [String: String], port: UInt16) {
        self.listener = listener
        self.session = session
        self.headers = headers
        self.port = port
        listener.newConnectionHandler = { [weak self] in self?.take($0) ?? $0.cancel() }
    }

    deinit { stop() }

    func stop() {
        listener.cancel()
        let (clients, idle) = open.withLock { o in
            defer { (o.clients, o.stopped) = ([:], true) }
            return (Array(o.clients.values), !o.stopped && o.asking == 0)
        }
        for c in clients { c.stop() }
        if idle { session.invalidateAndCancel() }
    }

    /// Before every request to the web; false after `stop`. A request made in a session that is closed
    /// already ends the whole app, so while one runs the session stays, and the last one closes it.
    private func begin() -> Bool {
        open.withLock { o in
            if !o.stopped { o.asking += 1 }
            return !o.stopped
        }
    }

    private func end() {
        let last = open.withLock { o in
            o.asking -= 1
            return o.stopped && o.asking == 0
        }
        if last { session.invalidateAndCancel() }
    }

    // ----- addresses

    /// The address here for one out there.
    func address(_ real: String) -> URL? {
        guard let url = URL(string: real), ["http", "https"].contains(url.scheme?.lowercased() ?? "") else { return nil }
        // The end stays the same: the player looks at it.
        let end = url.pathExtension.lowercased() == "m3u8" ? "list.m3u8" : "part"
        let name = Data(real.utf8).base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
        return URL(string: "http://127.0.0.1:\(port)/\(word)/\(name)/\(end)")
    }

    private func real(_ path: String) -> URL? {
        let parts = path.split(separator: "/", omittingEmptySubsequences: true)
        guard parts.count == 3, parts[0] == word else { return nil }
        var name = parts[1].replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        name += String(repeating: "=", count: (4 - name.count % 4) % 4)
        return Data(base64Encoded: name).flatMap { String(data: $0, encoding: .utf8) }.flatMap { URL(string: $0) }
    }

    /// A playlist from the core: all its pieces are in one file.
    func rewrite(_ playlist: String, of address: String) -> String {
        guard let own = self.address(address) else { return playlist }
        return playlist.replacingOccurrences(of: address, with: own.absoluteString)
    }

    /// A playlist from the web: every address in it, also the short ones that follow from its own.
    func rewrite(_ playlist: String, from base: URL) -> String {
        func own(_ text: String) -> String {
            URL(string: text, relativeTo: base).flatMap { address($0.absoluteString)?.absoluteString } ?? text
        }
        return playlist.split(separator: "\n", omittingEmptySubsequences: false).map { raw in
            let line = raw.hasSuffix("\r") ? String(raw.dropLast()) : String(raw)
            if line.isEmpty { return line }
            guard line.hasPrefix("#") else { return own(line) }
            guard let from = line.range(of: "URI=\""), let to = line[from.upperBound...].firstIndex(of: "\"") else { return line }
            return line[..<from.upperBound] + own(String(line[from.upperBound..<to])) + line[to...]
        }.joined(separator: "\n")
    }

    #if !ISIM
    /// "socks5h://name:password@host:1080" as the system wants it.
    static func proxy(_ text: String) -> ProxyConfiguration? {
        guard let url = URLComponents(string: text), let host = url.host, !host.isEmpty else { return nil }
        let kind = url.scheme?.lowercased() ?? ""
        let number = url.port ?? (kind.hasPrefix("socks") ? 1080 : kind == "https" ? 443 : 80)
        guard let raw = UInt16(exactly: number), let port = NWEndpoint.Port(rawValue: raw) else { return nil }
        let place = NWEndpoint.hostPort(host: NWEndpoint.Host(host), port: port)
        var out: ProxyConfiguration
        switch kind {
        case "socks5", "socks5h": out = ProxyConfiguration(socksv5Proxy: place)
        case "http": out = ProxyConfiguration(httpCONNECTProxy: place)
        case "https": out = ProxyConfiguration(httpCONNECTProxy: place, tlsOptions: .init())
        default: return nil
        }
        if let user = url.user, !user.isEmpty { out.applyCredential(username: user, password: url.password ?? "") }
        return out
    }
    #endif

    // ----- one connection

    private func take(_ connection: NWConnection) {
        let client = Client(connection: connection, relay: self)
        let late = open.withLock { o in
            if !o.stopped { o.clients[ObjectIdentifier(client)] = client }
            return o.stopped
        }
        // One that was never started can't be closed: whoever asked would wait for a minute.
        client.start(on: queue)
        if late { client.stop() }
    }

    private func gone(_ client: Client) { _ = open.withLock { $0.clients.removeValue(forKey: ObjectIdentifier(client)) } }

    /// Reads one request, answers it and closes: the player opens another for the next piece.
    private final class Client: Sendable {
        private let connection: NWConnection
        private let relay: Weak
        private let head = Locked(Data())
        private let work = Locked(Work())

        private struct Work {
            var task: Task<Void, Never>?
            /// `stop` was here. It can come before the start and in the middle of it.
            var over = false
        }

        private struct Weak: @unchecked Sendable { weak var it: Relay? }

        init(connection: NWConnection, relay: Relay) {
            self.connection = connection
            self.relay = Weak(it: relay)
        }

        func start(on queue: DispatchQueue) {
            connection.stateUpdateHandler = { [weak self] state in
                switch state {
                case .failed, .cancelled: self?.stop()
                default: break
                }
            }
            connection.start(queue: queue)
            if work.withLock({ $0.over }) { connection.cancel() } else { more() }
        }

        func stop() {
            work.withLock { w in defer { (w.task, w.over) = (nil, true) }; return w.task }?.cancel()
            connection.cancel()
            relay.it?.gone(self)
        }

        private func more() {
            connection.receive(minimumIncompleteLength: 1, maximumLength: 16 << 10) { [weak self] data, _, end, error in
                guard let self else { return }
                let all = head.withLock { h -> Data in
                    if let data { h.append(data) }
                    return h
                }
                if let to = all.firstRange(of: Data("\r\n\r\n".utf8)) {
                    let text = String(decoding: all[..<to.lowerBound], as: UTF8.self)
                    let task = Task { [weak self] in await self?.answer(text) ?? () }
                    let over = work.withLock { w in
                        if !w.over { w.task = task }
                        return w.over
                    }
                    if over { task.cancel() } else { watch() }
                } else if end || error != nil || all.count > 32 << 10 {
                    stop()
                } else {
                    more()
                }
            }
        }

        /// The player closes the connection when it doesn't want the rest; then nothing more is
        /// read from the web either.
        private func watch() {
            connection.receive(minimumIncompleteLength: 1, maximumLength: 1024) { [weak self] _, _, end, error in
                if end || error != nil { self?.stop() } else { self?.watch() }
            }
        }

        private func answer(_ text: String) async {
            defer { stop() }
            let lines = text.components(separatedBy: "\r\n")
            let first = lines.first?.split(separator: " ") ?? []
            guard first.count >= 2, first[0] == "GET" || first[0] == "HEAD", let relay = relay.it, let url = relay.real(String(first[1])) else {
                return await send("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            }
            guard relay.begin() else { return }
            defer { relay.end() }
            var ask = URLRequest(url: url)
            ask.httpMethod = String(first[0])
            for (k, v) in relay.headers { ask.setValue(v, forHTTPHeaderField: k) }
            for line in lines.dropFirst() where line.lowercased().hasPrefix("range:") {
                ask.setValue(line.dropFirst(6).trimmingCharacters(in: .whitespaces), forHTTPHeaderField: "Range")
            }
            do {
                let (bytes, answer) = try await relay.session.bytes(for: ask)
                guard let http = answer as? HTTPURLResponse else { return }
                let kind = http.value(forHTTPHeaderField: "Content-Type") ?? "application/octet-stream"
                if kind.lowercased().contains("mpegurl") || url.pathExtension.lowercased() == "m3u8" {
                    var data = Data()
                    for try await b in bytes {
                        data.append(b)
                        if data.count > 8 << 20 { return }
                    }
                    let out = Data(relay.rewrite(String(decoding: data, as: UTF8.self), from: http.url ?? url).utf8)
                    await send("HTTP/1.1 \(http.statusCode) OK\r\nContent-Type: \(kind)\r\nContent-Length: \(out.count)\r\nConnection: close\r\n\r\n")
                    return await send(out)
                }
                var head = "HTTP/1.1 \(http.statusCode) \(http.statusCode == 206 ? "Partial Content" : "OK")\r\nContent-Type: \(kind)\r\nConnection: close\r\n"
                for name in ["Content-Length", "Content-Range", "Accept-Ranges"] {
                    if let v = http.value(forHTTPHeaderField: name) { head += "\(name): \(v)\r\n" }
                }
                await send(head + "\r\n")
                var part = Data(capacity: 64 << 10)
                for try await b in bytes {
                    part.append(b)
                    if part.count >= 64 << 10 {
                        // Waits until it is taken, so a slow player doesn't fill the memory.
                        await send(part)
                        part.removeAll(keepingCapacity: true)
                    }
                }
                await send(part)
            } catch {
                await send("HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            }
        }

        private func send(_ text: String) async { await send(Data(text.utf8)) }

        private func send(_ data: Data) async {
            guard !data.isEmpty, !Task.isCancelled else { return }
            await withCheckedContinuation { (wait: CheckedContinuation<Void, Never>) in
                connection.send(content: data, completion: .contentProcessed { _ in wait.resume() })
            }
        }
    }
}
