import Foundation
import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// What has just begun, wherever it was begun: a link in "Add download", a page in the browser, a
/// video in Prism Tube, something shared. A small slip over the bar shows it (`SlipBar`), the icon of
/// Downloads lights up (`arrivals`), its row on the home screen too (`fresh`), and the button that
/// was tapped says how it goes on (`stage`).
@Observable
final class Slip {
    static let shared = Slip()

    enum Now: Equatable {
        /// Tapped, and the page or the server is being asked.
        case looking(id: String, title: String, video: Bool)
        /// In the list; their state is read from there. `shared`: from another app.
        case started([String], shared: Bool)
        case done(String)
    }

    private(set) var now: Now?
    /// One more with every download that begins; the ray flies then.
    private(set) var arrivals = 0
    /// Downloads that came in the last seconds.
    private(set) var fresh: Set<String> = []
    /// Addresses the core is being asked about.
    private(set) var asking: Set<String> = []
    @ObservationIgnored private var tokens = 0
    /// Downloads whose beginning was shown. It is told twice, by the call and by an event, and the
    /// second time must not bring the older one back over what has begun since.
    @ObservationIgnored private var told: [String] = []
    @ObservationIgnored private var cameAt = ContinuousClock.now - .seconds(60)
    /// What ended while the slip showed something that had just begun; it is said after that.
    @ObservationIgnored private var after: [Now] = []
    /// It can be read now: no message, sheet or selection is in its place. Set by `OverBar`.
    @ObservationIgnored var seen = true
    /// Takes the slip away after a while.
    @ObservationIgnored private var hiding: Task<Void, Never>?

    /// Something was tapped to be downloaded, and nobody has answered yet. For `Background`.
    @ObservationIgnored var begins: () -> Void = {}

    /// "Tell you when it's done?" stands in it once in its life; what the button does.
    var bell: (() -> Void)?
    /// It shows a download and can be read.
    var canOffer: Bool { if case .started = now { seen } else { false } }

    // ----- what happens

    /// Right after the tap, before anything is known. `over` ends it.
    func look(_ title: String, url: String, video: Bool = false) -> String {
        tokens += 1
        let id = "look.\(tokens)"
        asking.insert(url)
        show(.looking(id: id, title: title, video: video))
        begins()
        return id
    }

    /// The answer is here: a download (then the slip already shows it), a question or an error.
    func over(_ id: String, url: String? = nil) {
        if let url { asking.remove(url) }
        if case .looking(id, _, _) = now { if after.isEmpty { now = nil } else { show(after.removeFirst()) } }
    }

    func started(_ items: [Item], shared: Bool = false) {
        // What came by Prism Send has its own page.
        let new = items.filter { $0.kind != .received && !$0.trashed }
        guard !new.isEmpty else { return }
        if new.count == 1, let one = new.first, one.status == .completed { return finished(one) }
        let ids = new.map(\.id)
        let more = ids.filter { !told.contains($0) }
        guard !more.isEmpty else {
            if shared, case .started(let shown, false) = now, ids.contains(where: shown.contains) { now = .started(shown, shared: true) }
            return
        }
        told = (told + more).suffix(200)
        arrived(more)
        let at = ContinuousClock.now
        defer { cameAt = at }
        // Links of one tap come one after another and are one slip. What is added later has its own.
        if case .started(let old, let was) = now, at - cameAt < .milliseconds(1500) { return show(.started(old + more, shared: shared || was)) }
        show(.started(more, shared: shared))
    }

    private func arrived(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        arrivals += 1
        fresh.formUnion(ids)
        Task {
            try? await Task.sleep(for: .seconds(4))
            fresh.subtract(ids)
        }
    }

    func finished(_ item: Item) {
        guard item.kind != .received else { return }
        // Several run and the slip shows them all: it says it when the last one is here.
        if case .started(let ids, _) = now, ids.count > 1, ids.contains(item.id) { return }
        ended(item.id, .done(item.id))
    }

    func failed(_ item: Item) {
        guard !item.trashed, item.kind != .received else { return }
        ended(item.id, .started([item.id], shared: false))
    }

    /// What has just begun isn't pushed away by the end of something older.
    private func ended(_ id: String, _ new: Now) {
        switch now {
        case .looking: after = (after + [new]).suffix(3)
        case .started(let ids, _) where !ids.contains(id): after = (after + [new]).suffix(3)
        default: show(new)
        }
    }

    func close() {
        hiding?.cancel()
        now = nil
        after = []
        bell = nil
    }

    /// They wait for Wi-Fi: it may have dropped only for a moment, so not at once.
    private func waits(_ ids: [String], _ store: PrismStore) {
        Task { [weak store] in
            try? await Task.sleep(for: .milliseconds(1200))
            let still = ids.filter { store?.item($0)?.hold == .wifi }
            if !still.isEmpty, !still.allSatisfy(shows) { show(.started(still, shared: false)) }
        }
    }

    /// Counted here and not in the view, which is drawn again with every per cent. What went wrong is
    /// read longer; it stays in the list with its red state.
    private func show(_ new: Now) {
        now = new
        // Its row says already which of them are here; none of them comes once more on its own.
        if case .started(let ids, _) = new { after.removeAll { if case .done(let id) = $0 { ids.contains(id) } else { false } } }
        read = 0
        hiding?.cancel()
        // Until there is an answer it stays.
        if case .looking = new { return }
        hiding = Task { [weak self] in
            await self?.wait(UIAccessibility.isVoiceOverRunning ? 30 : 4.5)
            guard let self, !Task.isCancelled else { return }
            if case .started(let ids, _) = now, wrong(ids) { await wait(3) }
            if self.bell != nil { await wait(4) }
            guard !Task.isCancelled else { return }
            bell = nil
            if after.isEmpty { now = nil } else { show(after.removeFirst()) }
        }
    }

    /// A sheet covers it or has just gone. What has ended and was already read doesn't come back, and
    /// what ended under the sheet waits a moment: a download begun in the sheet is said first.
    func covered(_ on: Bool) {
        covers += 1
        if on {
            if ended, read >= 2 { close() }
            holds = true
        } else {
            Task { [covers] in
                try? await Task.sleep(for: .milliseconds(700))
                // Another sheet can have come in the meantime.
                if covers == self.covers { holds = false }
            }
        }
    }

    private var ended: Bool { if case .done = now { true } else { false } }
    private(set) var holds = false
    /// How often it was covered or uncovered.
    @ObservationIgnored private var covers = 0

    /// There is something to say now.
    var speaks: Bool { now != nil && !(holds && ended) }

    /// How long this one could be read.
    @ObservationIgnored private var read = 0.0

    /// Seconds in which it could be read. Under a message it waits, but not for long: then it's old.
    private func wait(_ seconds: Double) async {
        var (left, late, at) = (seconds, 15.0, ContinuousClock.now)
        while left > 0, late > 0, !Task.isCancelled {
            try? await Task.sleep(for: .seconds(min(left, 0.2)))
            // By the clock: on a busy phone a step takes longer than it should, and six seconds were
            // half a minute. A second at most: while the app was put away nobody read it.
            let now = ContinuousClock.now
            let gone = min((now - at) / .seconds(1), 1)
            at = now
            if seen { left -= gone; read += gone } else { late -= gone }
        }
    }

    /// Its row is shown in the list: for a moment it can be seen which one it is.
    func light(_ id: String) {
        fresh.insert(id)
        Task {
            try? await Task.sleep(for: .seconds(3))
            fresh.remove(id)
        }
    }

    /// One of them has failed. Set by `follow`.
    @ObservationIgnored private var wrong: ([String]) -> Bool = { _ in false }

    /// Follows the core, so nothing depends on where a download was begun.
    func follow(_ store: PrismStore) async {
        wrong = { [weak store] ids in ids.contains { store?.item($0)?.status == .failed } }
        for await event in store.events() {
            switch event {
            case .itemsAdded(let items): started(items)
            case .completed(let item):
                // Settings › When a download finishes › Show finished downloads. What the slip shows
                // already is still said to its end.
                if store.settings?.showCompletion != false || shows(item.id) { finished(item) }
            case .failed(let item): failed(item)
            case .mobileDataQuestion(let ids, _): if !ids.isEmpty { waits(ids, store) }
            case .share(let update):
                // A shared link has its row at once, with the same ID; that is shown then.
                if case .working = update.state { if !told.contains(update.id), store.item(update.id) == nil { show(.looking(id: update.id, title: update.title, video: Self.videoID(update.title) != nil)) } } else { over(update.id) }
            default: break
            }
        }
    }

    private func shows(_ id: String) -> Bool { if case .started(let ids, _) = now { ids.contains(id) } else { false } }

    // ----- the button that was tapped

    /// Where the download of an address is. It is said on the button itself.
    enum Stage: Equatable {
        case none
        case asking
        /// Its part, when known, or what is said before the first of it is here.
        case runs(String, Double?, String?)
        /// It is in the list and doesn't move: paused, queued, waits for Wi-Fi.
        case waits(String, String)
        case paused(String)
        case failed(String)
        case done(String)

        var moves: Bool {
            switch self {
            case .asking, .runs, .done: true
            case .none, .waits, .paused, .failed: false
            }
        }

        var isBad: Bool { if case .failed = self { true } else { false } }
    }

    func stage(of url: String, in store: PrismStore) -> Stage {
        if asking.contains(url) { return .asking }
        guard let item = store.items.last(where: { !$0.trashed && Self.same($0, url) }) else { return .none }
        return Self.stage(item, store)
    }

    static func stage(_ item: Item, _ store: PrismStore) -> Stage {
        switch item.status {
        case .completed: return .done(item.id)
        case .failed: return .failed(item.id)
        case _ where item.hold != nil && item.hold != .system: return .waits(item.id, item.look().title)
        case .paused: return .paused(item.id)
        case .queued, .idle: return .waits(item.id, item.look().title)
        default:
            let p = store.live(item.id).progress
            return .runs(item.id, item.fraction(p).flatMap { $0 > 0 ? $0 : nil }, item.looks(p) ? item.kind == .video ? t("Finding out…") : t("Starting…") : nil)
        }
    }

    /// Videos on YouTube have many addresses and one ID.
    nonisolated static func same(_ item: Item, _ url: String) -> Bool {
        if item.url == url || item.referer == url && item.kind == .video { return true }
        guard item.kind == .video, let id = videoID(url) else { return false }
        return videoID(item.url) == id
    }

    nonisolated static func videoID(_ url: String) -> String? {
        guard let u = URLComponents(string: url), let host = u.host?.lowercased() else { return nil }
        if host == "youtu.be" { return u.path.split(separator: "/").first.map(String.init) }
        guard host == "youtube.com" || host.hasSuffix(".youtube.com") else { return nil }
        if let v = u.queryItems?.first(where: { $0.name == "v" })?.value { return v }
        let parts = u.path.split(separator: "/")
        return parts.count == 2 && ["shorts", "live", "embed"].contains(parts[0]) ? String(parts[1]) : nil
    }
}

/// The slip itself. It stands over the bar of the app, covers nothing that matters and goes away by
/// itself, unless something went wrong.
struct SlipBar: View {
    /// Its turn has come (`OverBar`).
    var shown = true
    private let slip = Slip.shared
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm
    @Environment(\.dynamicTypeSize) private var letters
    @State private var drag = CGSize.zero
    @GestureState private var down = false
    @State private var job: ItemJob?

    var body: some View {
        ZStack {
            if shown, let face = face { plate(face).id(face.sign).transition(Moves.from(.bottom, calm)) }
        }
        .animation(Moves.change(calm), value: shown ? face?.sign : nil)
        .itemJobs($job) { _ in }
        .onChange(of: shown ? face?.spoken : nil) { _, said in if let said, UIAccessibility.isVoiceOverRunning { UIAccessibility.post(notification: .announcement, argument: said) } }
    }

    /// What is written on it now.
    private struct Face {
        enum Mark { case item(Item), looking, several }
        var sign: String
        var mark: Mark
        var title: String
        var state: String
        var tone: Tone = .neutral
        /// nil: no line. `.some(nil)`: how far isn't known.
        var part: Double??
        var button: (title: String, run: () async -> Void)?
        var items: [Item] = []
        var shared = false
        var spoken: String { "\(title). \(state)" }
    }

    private var face: Face? {
        switch slip.now {
        case nil: return nil
        case .looking(let id, let title, let video):
            return Face(sign: id, mark: .looking, title: title, state: video ? t("Finding the video…") : t("Finding out what it is…"), part: .some(nil))
        case .done(let id):
            guard let i = store.item(id), !i.trashed else { return nil }
            return Face(sign: "done." + id, mark: .item(i), title: i.title, state: Format.line(t("Downloaded"), i.size.map { Format.bytes($0) }), tone: .success, button: (t("Open"), { open(i) }), items: [i])
        case .started(let ids, let shared):
            let all = ids.compactMap { store.item($0) }.filter { !$0.trashed }
            guard let first = all.first else { return nil }
            return all.count == 1 ? one(first, shared) : several(all, shared)
        }
    }

    private func one(_ i: Item, _ shared: Bool) -> Face {
        let p = store.live(i.id).progress
        var f = Face(sign: "item." + i.id, mark: .item(i), title: i.title, state: "", items: [i], shared: shared)
        f.button = (t("Show"), { show(i) })
        switch i.status {
        case .failed:
            f.state = i.error.map { t($0) } ?? t("A download failed")
            f.tone = .danger
            f.button = (i.help?.title ?? t("Try again"), {
                slip.close()
                await actions.repair(i, nav: nav) { job = ItemJob($0, $1) }
            })
        case .completed:
            f.state = Format.line(t("Downloaded"), i.size.map { Format.bytes($0) })
            f.tone = .success
            f.button = (t("Open"), { open(i) })
        default:
            if i.hold == .wifi {
                f.state = Format.line(t("Waiting for Wi-Fi"), i.size.map { Format.bytes($0) })
                f.tone = .warning
                f.button = (store.onlyWifi ? t("Settings") : t("Download now"), {
                    if store.onlyWifi { slip.close() }
                    await actions.overMobileData(i.id, nav: nav)
                })
            } else if i.hold == .offline {
                f.state = i.look().title
                f.tone = .warning
                f.button = (t("Open settings"), { if let url = URL(string: UIApplication.openSettingsURLString) { await UIApplication.shared.open(url) } })
            } else {
                // "Downloading · 3 %", as the ring and the row say it.
                let part = i.fraction(p)
                // What was only put aside: "Stopped" would say that somebody stopped it.
                let aside = i.status == .idle && i.downloaded == 0 ? (i.queueId == nil ? t("Added (message)") : t("Added to the queue")) : nil
                f.state = Format.line(aside ?? i.state(p).title, part.flatMap { $0 > 0 ? Format.percent($0) : nil }, p.flatMap { $0.speed > 0 ? Format.speed($0.speed) : nil })
                f.tone = i.state(p).tone
                if i.isRunning { f.part = .some(part) }
            }
        }
        return f
    }

    private func several(_ all: [Item], _ shared: Bool) -> Face {
        let failed = all.filter { $0.status == .failed }.count
        let left = all.filter { $0.status != .completed && $0.status != .failed }
        var done = 0.0, total = 0.0
        for i in all {
            guard let size = i.size, size > 0 else { continue }
            total += Double(size)
            done += Double(size) * (i.fraction(store.live(i.id).progress) ?? 0)
        }
        let part = total > 0 ? done / total : nil
        var f = Face(sign: "all", mark: .several, title: t("{count} downloads", ["count": all.count]), state: "", items: all, shared: shared)
        f.button = (t("Show"), { slip.close(); nav.go(.downloads) })
        if failed > 0 {
            f.state = t("Failed: {count}", ["count": failed])
            f.tone = .danger
        } else if !left.isEmpty, left.allSatisfy({ $0.hold == .wifi }) {
            f.state = Format.line(t("Waiting for Wi-Fi"), left.totalSize)
            f.tone = .warning
            f.button = (store.onlyWifi ? t("Settings") : t("Download now"), {
                if store.onlyWifi { slip.close() }
                await actions.overMobileData(left.map(\.id), nav: nav)
            })
        } else if let look = left.first?.look(), left.allSatisfy({ ($0.hold == .offline || [.idle, .paused].contains($0.status)) && $0.look().title == look.title }) {
            // None of them moves: without a connection, or in a queue that isn't started.
            f.state = look.title
            f.tone = look.tone
        } else if left.isEmpty {
            f.state = t("Downloaded")
            f.tone = .success
        } else {
            f.state = Format.line(t("Downloading"), part.map { Format.percent($0) })
            f.tone = .accent
            f.part = .some(part)
        }
        return f
    }

    /// To its row in the list, which lights up. A wide window has its detail beside the list.
    private func show(_ i: Item) {
        slip.close()
        Home.shared.reveal(i.id)
        if nav.wide { nav.show(item: i.id) } else { nav.go(.downloads) }
        slip.light(i.id)
    }

    private func open(_ i: Item) {
        slip.close()
        actions.opening(store.item(i.id) ?? i)
    }

    // ----- how it looks

    private func plate(_ f: Face) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            if letters.isAccessibilitySize {
                // Beside the button nothing of the name would be left.
                VStack(alignment: .trailing, spacing: 8) {
                    HStack(spacing: 12) { mark(f); words(f) }
                    button(f)
                }
            } else if f.tone == .danger || f.tone == .warning {
                // What went wrong is read whole: when it doesn't fit beside the button, that goes under it.
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 12) { mark(f); words(f); button(f) }
                    VStack(alignment: .trailing, spacing: 8) {
                        HStack(spacing: 12) { mark(f); words(f) }
                        button(f)
                    }
                }
            } else {
                HStack(spacing: 12) { mark(f); words(f); button(f) }
            }
            if let part = f.part { ProgressBeam(fraction: part, height: 4) }
            // Shared from another app nobody was asked about the quality.
            if f.shared, let i = f.items.first, f.items.count == 1, i.kind == .video, i.status != .completed {
                HStack(spacing: 8) {
                    ActionButton(t("Change quality"), kind: .ghost, small: true) {
                        slip.close()
                        await actions.changeQuality(i, nav: nav)
                    }
                    .accessibilityIdentifier("added.quality")
                    ActionButton(t("Cancel"), kind: .ghost, small: true) {
                        slip.close()
                        await actions.cancel(f.items)
                    }
                    .accessibilityIdentifier("added.cancel")
                }
                .padding(.vertical, -6)
            }
            if let bell = slip.bell {
                HStack(spacing: 8) {
                    Icon("bell", size: 18).foregroundStyle(theme.text2)
                    Text(t("Tell you when it's done?")).type(.label, most: 1.4).frame(maxWidth: .infinity, alignment: .leading)
                    ActionButton(t("Turn on"), kind: .ghost, small: true) {
                        slip.bell = nil
                        bell()
                    }
                    .fixedSize()
                    .accessibilityIdentifier("slip.bell")
                }
                .padding(.leading, 6)
                .padding(.vertical, -6)
            }
        }
        .padding(.leading, 12)
        .padding(.vertical, 10)
        .floatClose { slip.close() }
        .floats()
        .frame(maxWidth: 520)
        .padding(.horizontal, 16)
        .offset(x: drag.width, y: max(0, drag.height))
        .opacity(1 - min(0.7, Double(abs(drag.width) + max(0, drag.height)) / 260))
        .gesture(
            DragGesture(minimumDistance: 10)
                .updating($down) { _, down, _ in down = true }
                .onChanged { drag = $0.translation }
                .onEnded { v in
                    if v.translation.height > 26 || abs(v.translation.width) > 90 { slip.close() }
                    withAnimation(Moves.quick(calm)) { drag = .zero }
                }
        )
        .settles(down) { if drag != .zero { withAnimation(Moves.quick(calm)) { drag = .zero } } }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("slip")
    }

    private func words(_ f: Face) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            // Its length doesn't decide where the button is.
            Text(f.title).type(.strong, most: 1.4).lineLimit(1).truncationMode(.middle).frame(minWidth: 0, idealWidth: 0, maxWidth: .infinity, alignment: .leading)
            Text(f.state).type(.caption, digits: true, most: 1.4).foregroundStyle(f.tone == .neutral ? theme.text2 : theme.tone(f.tone)).lineLimit(f.tone == .danger ? 4 : 1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func button(_ f: Face) -> some View {
        if let button = f.button {
            ActionButton(button.title, kind: f.tone == .danger || f.tone == .success ? .primary : .secondary, small: true) { await button.run() }.fixedSize()
                .accessibilityIdentifier("slip.show")
        }
    }

    @ViewBuilder private func mark(_ f: Face) -> some View {
        switch f.mark {
        case .item(let i): Thumbnail(i, width: 44, height: 44)
        case .several: IconTile("download", side: 44)
        case .looking: ProgressRing(fraction: nil).frame(width: 30, height: 30).frame(width: 44, height: 44)
        }
    }
}

/// Reads how far the download of an address is, apart from the page around it: that isn't drawn again
/// with every per cent.
struct Staged<Content: View>: View {
    let url: String
    @ViewBuilder let content: (Slip.Stage) -> Content
    @Environment(PrismStore.self) private var store

    var body: some View { content(Slip.shared.stage(of: url, in: store)) }
}

/// The button "Download" of a video or a file, which from the tap on says what happens with it:
/// Download → Finding out… → Downloading 12 % → Open.
struct StageButton: View {
    let stage: Slip.Stage
    var title: String = t("Download")
    var small = false
    var wide = false
    let download: () async -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        switch stage {
        case .none: ActionButton(title, icon: "download", small: small, wide: wide, action: download).accessibilityIdentifier("stage.download")
        case .asking: said(t("Finding out…"), nil, nil)
        case .runs(let id, let part, _): said(stage.said ?? "", id, .some(part))
        case .waits(let id, let why): said(why, id, nil, icon: "status-paused")
        case .paused(let id):
            ActionButton(t("Resume"), icon: "download", small: small, wide: wide) { if let i = store.item(id) { await actions.main(i) } }
        case .failed(let id):
            ActionButton(t("Try again"), icon: "retry", small: small, wide: wide) { if let i = store.item(id) { await actions.main(i) } }
        case .done(let id):
            ActionButton(t("Open"), icon: store.item(id)?.openIcon ?? "open-file", small: small, wide: wide) { if let i = store.item(id) { actions.opening(i) } }.accessibilityIdentifier("stage.open")
        }
    }

    /// It isn't a thing to tap again but a sign; tapped it leads to the download.
    private func said(_ text: String, _ id: String?, _ part: Double??, icon: String? = nil) -> some View {
        Button { if let id { nav.leave(); nav.show(item: id) } } label: {
            HStack(spacing: 9) {
                if let icon { Icon(icon, size: 18) } else { ProgressRing(fraction: part ?? nil, width: 2.5).frame(width: 20, height: 20) }
                Text(text).type(small ? .label : .button, digits: true).fontWeight(.semibold).lineLimit(1).minimumScaleFactor(0.8)
            }
            .foregroundStyle(theme.accent)
            .padding(.horizontal, small ? 14 : 20)
            .frame(maxWidth: wide ? .infinity : nil, minHeight: small ? Look.small : Look.button)
            .background(theme.selected, in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(PressStyle())
        .disabled(id == nil)
        .accessibilityIdentifier("stage.runs")
    }
}

/// The same at the end of a row, where only an icon fits.
struct StageIcon: View {
    let stage: Slip.Stage
    let name: String
    let download: () async -> Void
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        switch stage {
        case .none: IconButton("download", t("Download {name}", ["name": name]), kind: .accent, action: download)
        case .asking: ring(nil).accessibilityLabel(t("Finding out…"))
        case .runs(_, let part, _): ring(part).accessibilityLabel(stage.said ?? "")
        case .waits(_, let why): Icon("status-paused", size: 20).foregroundStyle(theme.warning).frame(width: 44, height: 44).accessibilityLabel(why)
        case .paused(let id): IconButton("resume", t("Resume"), kind: .accent) { if let i = store.item(id) { await actions.main(i) } }
        case .failed(let id): IconButton("retry", t("Try again"), kind: .accent) { if let i = store.item(id) { await actions.main(i) } }
        case .done(let id): IconButton(store.item(id)?.openIcon ?? "open-file", t("Open"), kind: .accent) { if let i = store.item(id) { actions.opening(i) } }
        }
    }

    private func ring(_ part: Double?) -> some View {
        ProgressRing(fraction: part).frame(width: 24, height: 24).frame(width: 44, height: 44).accessibilityElement()
    }
}

extension Slip.Stage {
    /// Said in the second line of a row; nil while nothing has begun.
    var said: String? {
        switch self {
        case .none: nil
        case .asking: t("Finding out…")
        case .runs(_, let part, let begins): begins ?? part.map { t("Downloading {percent}", ["percent": Format.percent($0)]) } ?? t("Downloading")
        case .waits(_, let why): why
        case .paused: t("Paused")
        case .failed: t("Failed")
        case .done: t("Downloaded")
        }
    }
}
