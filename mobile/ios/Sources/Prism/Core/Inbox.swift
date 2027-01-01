import Foundation
import PrismCore
import PrismShared

/// Takes over what the Share extension saved: links go to the core, finished files into the list.
/// An entry is deleted only after the core has it, so a killed app loses nothing.
final class Inbox {
    private let store: PrismStore
    private let actions: Actions
    /// Entries being worked on: a new signal must not take them twice.
    private var taking: Set<String> = []
    /// Entries whose question is on the screen or was; they go when it is answered.
    private var asked: Set<String> = []
    /// Everything taken in this run: the address that opened Prism brings the same thing once more.
    private var seen: Set<String> = []
    /// Came in an address before the core was here.
    private var early: [SharedLink] = []
    private static let mark = "inbox."
    /// Shared files for a screen: a .torrent, or files to send and convert. With the question about
    /// a torrent goes the mark that comes back to `answered`.
    var files: ([URL], String?) -> Void = { _, _ in }
    /// The system had downloaded this one before Prism was opened.
    var adopted: (Item) -> Void = { _ in }

    init(store: PrismStore, actions: Actions) {
        self.store = store
        self.actions = actions
    }

    /// Follows the extension while the app runs.
    func start() {
        SharedInbox.watch { [weak self] in Task { @MainActor in self?.take() } }
        take()
        for link in early { take(link) }
        early = []
    }

    /// The Share extension saved this one here, or did just before Prism was opened.
    func knows(_ id: String) -> Bool { seen.contains(id) || SharedInbox.shared?.entry(id) != nil }

    /// What came only in the address: this copy was signed without an App Group, or with two that differ.
    func take(_ link: SharedLink) {
        guard store.core != nil else { return early.append(link) }
        guard !knows(link.id) else { return }
        seen.insert(link.id)
        Task { await actions.add(link.text, title: link.title) }
    }

    func take() {
        guard store.core != nil, let inbox = SharedInbox.shared else { return }
        for e in inbox.all() where !taking.contains(e.id) && !asked.contains(e.id) {
            taking.insert(e.id)
            seen.insert(e.id)
            Task {
                await take(e, inbox)
                taking.remove(e.id)
            }
        }
    }

    /// The user has answered or closed a question. False when it wasn't one of these.
    func answered(_ share: String) -> Bool {
        guard share.hasPrefix(Self.mark) else { return false }
        let id = String(share.dropFirst(Self.mark.count))
        if asked.remove(id) != nil { SharedInbox.shared?.remove(id) }
        // Another one may have had to give its place on the screen to this one: now it's its turn.
        asked = []
        take()
        return true
    }

    private func take(_ e: SharedEntry, _ inbox: SharedInbox) async {
        if let fetch = e.fetch {
            switch fetch.state {
            case .running:
                // The system is at it. Nearly done it may finish; else the core is faster. Only now
                // the app joins that session: one process at a time can have it, and an extension
                // that came second couldn't download anything.
                SharedFetch.shared.attach(finished: { [weak self] _ in Task { @MainActor in self?.take() } })
                let keeps = await SharedFetch.shared.keeps(e.id)
                let now = inbox.entry(e.id)
                if now?.fetch?.state == .done { return await adopt(now ?? e, inbox) }
                if !keeps || now?.fetch?.state == .failed { await share(fetch.url, e, inbox) }
            case .done: await adopt(e, inbox)
            case .failed: await share(fetch.url, e, inbox)
            }
        } else if let file = e.file {
            do {
                let copy = try Folders.keep(inbox.url(file), as: e.title)
                // A torrent is a question; until it is answered it is asked again after a restart.
                let question = copy.pathExtension.lowercased() == "torrent"
                files([copy], question ? Self.mark + e.id : nil)
                if question { asked.insert(e.id) } else { inbox.remove(e.id) }
            } catch {
                appLog(level: "warn", message: "a shared file can't be taken now: \(error)")
                // On a full disk it waits there for the next time; a file that is gone doesn't.
                if !FileManager.default.fileExists(atPath: inbox.url(file).path) { inbox.remove(e.id) }
            }
        } else {
            await share(e.text, e, inbox)
        }
    }

    private func adopt(_ e: SharedEntry, _ inbox: SharedInbox) async {
        guard let core = store.core, let fetch = e.fetch else { return }
        guard let file = fetch.file, FileManager.default.fileExists(atPath: inbox.url(file).path) else { return await share(fetch.url, e, inbox) }
        do {
            let item = try await core.adoptFetched(file: FetchedFile(url: fetch.url, path: inbox.url(file).path, fileName: fetch.name))
            inbox.remove(e.id)
            adopted(item)
        } catch {
            appLog(level: "warn", message: "a file of the Share extension wasn't taken: \(error)")
            await share(fetch.url, e, inbox)
        }
    }

    private func share(_ text: String, _ e: SharedEntry, _ inbox: SharedInbox) async {
        if await actions.add(text, title: e.title) != nil { inbox.remove(e.id) }
    }
}
