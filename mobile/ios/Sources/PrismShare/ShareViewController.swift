import PrismShared
import SwiftUI
import UIKit
import UniformTypeIdentifiers
import UserNotifications

/// "Prism" in the Share sheet of other apps.
///
/// The first thing it does is to write down what was shared, so nothing is lost whatever happens
/// next. Then it tries to open Prism, which takes it from there. When the system doesn't let it,
/// a direct link to a file is given to the system to download, anything else waits for Prism.
@objc(ShareViewController)
final class ShareViewController: UIViewController {
    private let model = ShareModel()

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        let prefs = SharedPrefs.load()
        Language.shared.use(prefs.language)
        let host = UIHostingController(rootView: SharePanel(
            model: model, prefs: prefs, close: { [weak self] in self?.close() }, open: { [weak self] in self?.openAgain() }
        ))
        host.view.backgroundColor = .clear
        addChild(host)
        host.view.frame = view.bounds
        host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(host.view)
        host.didMove(toParent: self)
        Task { await work(prefs) }
    }

    private func work(_ prefs: SharedPrefs) async {
        let items = (extensionContext?.inputItems as? [NSExtensionItem]) ?? []
        // A file that is only in iCloud can take minutes, and then the panel must not just stand there.
        let watch = Task { [model] in
            try? await Task.sleep(for: .seconds(4))
            while !Task.isCancelled {
                model.slow = true
                model.part = Shared.fetching.withLock { $0 }?.fractionCompleted
                try? await Task.sleep(for: .milliseconds(500))
            }
        }
        let read = await Shared.read(items)
        watch.cancel()
        guard !closed else { return }
        guard var entry = read else {
            model.phase = Shared.late.withLock { $0 } ? .late : .nothing
            return
        }
        model.name = entry.title ?? entry.text
        guard let inbox = SharedInbox.shared else {
            if let file = entry.file {
                // A file can't travel in an address. Better to say so than to open Prism with nothing.
                try? FileManager.default.removeItem(at: URL(fileURLWithPath: file).deletingLastPathComponent())
                model.phase = .noFile
                return
            }
            // Signed without an App Group: the link can still travel in the address that opens Prism.
            model.text = entry.text
            model.phase = await open(.shared(SharedLink(entry))) ? .opened : .noGroup
            if model.phase == .opened { close() }
            return
        }
        let given = entry.file
        do {
            // Moved, not copied: nobody would delete the first one, and a film is gigabytes.
            entry.file = try entry.file.map { try inbox.take(URL(fileURLWithPath: $0), name: entry.title, move: true) }
            try inbox.save(entry)
        } catch {
            if let file = entry.file, let given {
                for left in [inbox.url(file), URL(fileURLWithPath: given)] { try? FileManager.default.removeItem(at: left) }
            }
            model.text = entry.text
            model.phase = .notSaved
            return
        }
        model.phase = .saved
        model.entry = entry.id
        // The address has the text too: some signing tools give the app another App Group than the
        // extension, and then the app doesn't find what was saved here.
        if await open(.shared(SharedLink(entry))) {
            model.phase = .opened
            close()
            return
        }
        // Prism took it anyway (it runs in the background).
        if inbox.entry(entry.id) == nil {
            model.phase = .taken
        } else if entry.file == nil, let url = entry.link, await SharedFetch.isFile(url) {
            let started: ()? = try? SharedFetch.shared.start(entry, url: url, mobileData: prefs.mobileData)
            model.phase = started == nil ? .waiting : .fetching
            // When the system can't do it, it says so at once. Then the panel must not claim it does.
            try? await Task.sleep(for: .seconds(1))
            if inbox.entry(entry.id)?.fetch?.state == .failed { model.phase = .waiting }
        } else {
            model.phase = .waiting
        }
        if model.phase == .waiting { await remind(entry, prefs) }
        try? await Task.sleep(for: .seconds(UIAccessibility.isVoiceOverRunning ? 12 : 4))
        close()
    }

    private func openAgain() {
        guard let id = model.entry else { return }
        Task { if await open(SharedInbox.shared?.entry(id).map { .shared(SharedLink($0)) } ?? .inbox(id)) { close() } }
    }

    private var closed = false

    private func close() {
        guard !closed else { return }
        closed = true
        Shared.fetching.withLock { $0 }?.cancel()
        extensionContext?.completeRequest(returningItems: nil)
    }

    /// Extensions have no official way to open their app. The application object at the end of the
    /// responder chain does it on today's systems; when it doesn't, the answer is no.
    private func open(_ link: PrismLink) async -> Bool {
        guard let url = link.url, let app = await application() else { return false }
        return await Once.answer(within: 2.5, or: false) { answer in app.open(url, options: [:]) { answer($0) } }
    }

    /// The chain leads there only when the panel is on the screen, and a link is read before that.
    private func application() async -> UIApplication? {
        for _ in 0..<30 {
            var responder: UIResponder? = self
            while let r = responder, !(r is UIApplication) { responder = r.next }
            if let app = responder as? UIApplication { return app }
            try? await Task.sleep(for: .milliseconds(50))
        }
        return nil
    }

    private func remind(_ entry: SharedEntry, _ prefs: SharedPrefs) async {
        guard prefs.notifications else { return }
        let content = UNMutableNotificationContent()
        content.title = t("Saved to Prism")
        content.body = prefs.hideNames
            ? t("Open Prism to download it.")
            : t("Open Prism to download {name}.", ["name": String((entry.title ?? entry.text).prefix(120))])
        content.userInfo = ["inbox": entry.id]
        content.threadIdentifier = "share"
        // Without the permission nothing shows; the panel has said the same.
        try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "inbox." + entry.id, content: content, trigger: nil))
    }
}

/// Reads what another app shares. (The callbacks come on other threads, so they are `@Sendable`.)
@MainActor
enum Shared {
    /// The file being fetched by the app it is from; the panel shows how far it is.
    nonisolated static let fetching = Locked<Progress?>(nil)
    /// It wasn't here in time.
    nonisolated static let late = Locked(false)

    static func read(_ items: [NSExtensionItem]) async -> SharedEntry? {
        var links: [String] = []
        var texts: [String] = []
        var files: [NSItemProvider] = []
        var title: String?
        for item in items {
            title = title ?? item.attributedTitle?.string ?? item.attributedContentText?.string
            for provider in item.attachments ?? [] {
                if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) || isFile(provider) {
                    files.append(provider)
                } else if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
                    if let link = await load(provider, UTType.url) { links.append(link) }
                } else if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
                    if let text = await load(provider, UTType.plainText) { texts.append(text) }
                }
            }
        }
        // A post comes as its link and a small picture of it; the link is what was meant.
        if links.isEmpty, !texts.contains(where: { $0.contains("://") }) {
            for provider in files { if let entry = await file(provider) { return entry } }
        }
        let text = (links.isEmpty ? texts : links).joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty {
            guard let t = title?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty else { return nil }
            return SharedEntry(text: t)
        }
        if title?.trimmingCharacters(in: .whitespacesAndNewlines) == text { title = nil }
        return SharedEntry(text: String(text.prefix(200_000)), title: title.map { String($0.prefix(300)) })
    }

    private static func isFile(_ provider: NSItemProvider) -> Bool {
        let url = provider.hasItemConformingToTypeIdentifier(UTType.url.identifier)
        let text = provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) && provider.suggestedName == nil
        return !url && !text && provider.hasItemConformingToTypeIdentifier(UTType.data.identifier)
    }

    /// A link or a text. The other app may never answer, and then the panel must not wait for ever.
    private static func load(_ provider: NSItemProvider, _ type: UTType) async -> String? {
        await Once.answer(within: 10, or: nil) { answer in
            provider.loadItem(forTypeIdentifier: type.identifier) { @Sendable value, _ in
                switch value {
                case let url as URL: answer(url.absoluteString)
                case let text as String: answer(text)
                case let text as NSAttributedString: answer(text.string)
                case let data as Data: answer(String(data: data, encoding: .utf8))
                default: answer(nil)
                }
            }
        }
    }

    /// The given file lives only until the callback ends, so it is copied inside it.
    private static func file(_ provider: NSItemProvider) async -> SharedEntry? {
        let type = provider.registeredTypeIdentifiers.first { $0 != UTType.fileURL.identifier } ?? UTType.data.identifier
        // Its own address has the whole name; the copy below may be called just "something.data".
        var real: String?
        if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier), let url = await load(provider, UTType.fileURL).flatMap(URL.init(string:)), url.isFileURL {
            real = url.lastPathComponent
        }
        let name = real ?? provider.suggestedName
        let ending = real.map { ($0 as NSString).pathExtension } ?? ""
        // Ten minutes: nobody looks at the panel longer, and iOS keeps it only as long as the app under it.
        let got: Got = await Once.answer(within: 600, or: .late) { answer in
            let progress = provider.loadFileRepresentation(forTypeIdentifier: type) { @Sendable url, _ in
                guard let url else { return answer(.nothing) }
                let copy = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
                let to = copy.appendingPathComponent(url.lastPathComponent)
                // Apps like to leave the ending out, and by it Prism knows a torrent.
                let ext = ending.isEmpty ? url.pathExtension : ending
                let title = SharedInbox.name(name ?? url.lastPathComponent, ext: ext, torrent: SharedInbox.isTorrent(url))
                do {
                    try FileManager.default.createDirectory(at: copy, withIntermediateDirectories: true)
                    try FileManager.default.copyItem(at: url, to: to)
                    answer(.file(SharedEntry(title: title, file: to.path)))
                } catch {
                    answer(.nothing)
                }
            }
            fetching.withLock { $0 = progress }
        }
        fetching.withLock { $0?.cancel(); $0 = nil }
        switch got {
        case .file(let entry): return entry
        case .late: late.withLock { $0 = true }
        case .nothing: break
        }
        return nil
    }

    private enum Got: Sendable { case file(SharedEntry), nothing, late }
}

extension SharedEntry {
    /// The only link of the text, when it is nothing but a link.
    fileprivate var link: URL? {
        let words = text.split(whereSeparator: \.isWhitespace)
        guard words.count == 1, let url = URL(string: String(words[0])), url.host != nil else { return nil }
        return url
    }
}
