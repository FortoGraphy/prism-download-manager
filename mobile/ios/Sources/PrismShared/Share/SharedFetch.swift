import Foundation

/// Lets the system download a shared file while Prism doesn't run. The Share extension starts it,
/// the app (woken by the system when it is done) puts the file into the list.
public final class SharedFetch: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    public static let shared = SharedFetch()

    private struct State {
        var session: URLSession?
        var done: (@Sendable () -> Void)?
        var finished: (@Sendable (SharedEntry) -> Void)?
    }

    private let state = Locked(State())

    /// One per app: extensions of a sideloaded app may not add more.
    public static var sessionID: String { AppFiles.bundleID + ".share" }

    private var session: URLSession {
        state.withLock { s in
            if let session = s.session { return session }
            let c = URLSessionConfiguration.background(withIdentifier: Self.sessionID)
            c.sharedContainerIdentifier = AppGroup.id
            c.sessionSendsLaunchEvents = true
            c.isDiscretionary = false
            c.httpMaximumConnectionsPerHost = 4
            c.timeoutIntervalForResource = 24 * 3600
            let session = URLSession(configuration: c, delegate: self, delegateQueue: nil)
            s.session = session
            return session
        }
    }

    public func start(_ entry: SharedEntry, url: URL, mobileData: Bool) throws {
        guard let inbox = SharedInbox.shared else { return }
        var e = entry
        e.fetch = .init(url: url.absoluteString, state: .running)
        try inbox.save(e)
        var request = URLRequest(url: url)
        request.allowsCellularAccess = mobileData
        request.allowsExpensiveNetworkAccess = mobileData
        request.allowsConstrainedNetworkAccess = mobileData
        let task = session.downloadTask(with: request)
        task.taskDescription = e.id
        task.resume()
    }

    /// The app connects to the session again: when the system asks for it, or after a start with
    /// something still running. `finished` gets every entry whose file came or failed.
    public func attach(finished: @escaping @Sendable (SharedEntry) -> Void, done: (@Sendable () -> Void)? = nil) {
        state.withLock {
            $0.finished = finished
            if let done { $0.done = done }
        }
        _ = session
    }

    /// The app wants to download the entry itself. True when it mustn't: it has just ended and the news of
    /// it is on its way. With more than half of it there it waits, as long as more is coming.
    public func keeps(_ id: String) async -> Bool {
        // The system doesn't always answer after the app slept, and nothing may wait for it for ever.
        let session = session
        guard let all: [URLSessionTask] = await Once.answer(within: 3, or: nil, { answer in session.getAllTasks { answer($0) } }) else { return false }
        let tasks = all.filter { $0.taskDescription == id }
        var (had, still) = (Int64(-1), 0)
        while still < 8, tasks.contains(where: { $0.state == .running && $0.countOfBytesExpectedToReceive > 0 && $0.countOfBytesReceived * 2 > $0.countOfBytesExpectedToReceive }) {
            if let fetch = SharedInbox.shared?.entry(id)?.fetch, fetch.state != .running { return true }
            let got = tasks.reduce(0) { $0 + $1.countOfBytesReceived }
            (had, still) = (got, got == had ? still + 1 : 0)
            try? await Task.sleep(for: .seconds(1))
        }
        tasks.forEach { $0.cancel() }
        // The session may exist only since now, and what ended before it comes a moment later. It
        // can be the whole file, so it is worth the wait.
        for _ in 0..<(tasks.isEmpty ? 20 : 3) {
            if let fetch = SharedInbox.shared?.entry(id)?.fetch, fetch.state != .running { return true }
            try? await Task.sleep(for: .milliseconds(100))
        }
        return false
    }

    private func finish(_ task: URLSessionTask, _ change: (inout SharedEntry.Fetch) -> Void) {
        guard let inbox = SharedInbox.shared, let id = task.taskDescription, var e = inbox.entry(id), var f = e.fetch else { return }
        change(&f)
        e.fetch = f
        try? inbox.save(e)
        state.withLock { $0.finished }?(e)
    }

    public func urlSession(_ session: URLSession, downloadTask task: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        // Nobody waits for it any more: the app has downloaded it, or the user deleted it.
        guard let id = task.taskDescription, SharedInbox.shared?.entry(id)?.fetch != nil else { return }
        let answer = task.response as? HTTPURLResponse
        // A web page instead of the file (an expired link, a sign-in) is not the file.
        let page = answer?.mimeType?.contains("html") ?? false
        let file = answer.map { (200..<300).contains($0.statusCode) } == true && !page
            ? try? SharedInbox.shared?.take(location, name: answer?.suggestedFilename, move: true) : nil
        finish(task) {
            $0.state = file == nil ? .failed : .done
            $0.file = file
            $0.name = answer?.suggestedFilename
        }
    }

    public func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard let error, (error as NSError).code != NSURLErrorCancelled else { return }
        finish(task) { $0.state = .failed }
    }

    public func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        state.withLock { s in
            defer { s.done = nil }
            return s.done
        }?()
    }

    // ----- is it a file?

    /// Whether the address is a file itself, not a page. Asks the server for the header only.
    public static func isFile(_ url: URL) async -> Bool {
        guard let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "http" else { return false }
        // The core understands these; the bytes alone are no use.
        if ["torrent", "m3u8", "mpd"].contains(url.pathExtension.lowercased()) { return false }
        var request = URLRequest(url: url, timeoutInterval: 6)
        request.httpMethod = "HEAD"
        guard let (_, response) = try? await URLSession.shared.data(for: request),
              let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode)
        else { return false }
        let type = http.mimeType?.lowercased() ?? ""
        if type.contains("mpegurl") || type.contains("dash+xml") || type.contains("bittorrent") { return false }
        if http.value(forHTTPHeaderField: "Content-Disposition")?.lowercased().hasPrefix("attachment") == true { return true }
        return ["application/", "video/", "audio/", "image/", "font/"].contains(where: type.hasPrefix)
            && !["html", "json", "xml", "javascript"].contains(where: type.contains)
    }
}
