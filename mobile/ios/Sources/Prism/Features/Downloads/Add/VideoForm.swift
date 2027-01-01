import PrismCore
import PrismShared
import SwiftUI

/// A video or a playlist: what the page offers and what the user picked of it.
@Observable
final class VideoForm: Identifiable {
    let url: String
    /// What the screen it was opened from already knows (Prism Tube), shown while the page is read.
    let title: String?
    let picture: String?
    private(set) var offer: VideoOffer?
    private(set) var problem: Problem?
    private(set) var reading = false

    /// `Quality.id`; for a playlist "2160", "0" (the best) or "audio".
    var quality: String?
    var container: String?
    var language: String?
    var subtitles: Set<String> = []
    var embed = true
    var from = 0.0
    var to = 0.0
    var picked: Set<UInt32> = []
    var oneAtATime = false
    var ownFolder = true
    var folder: String?
    var wifiOnly = false
    var at = Start.now
    /// What was tapped about mobile data.
    var data = MobileAnswer.unsaid
    /// "Change quality": the download whose place this one takes.
    @ObservationIgnored var replaces: String?
    /// The sign-in its page is read with again.
    @ObservationIgnored private var session: WebSession?
    var more = false
    @ObservationIgnored private var task: Task<VideoOffer, any Error>?

    init(url: String, title: String? = nil, picture: String? = nil) {
        self.url = url
        // What a list of Prism Tube has just shown needn't be read again.
        let id = Slip.videoID(url)
        self.title = title ?? id.flatMap { TubeDesk.shared.title(of: $0) }
        self.picture = picture ?? id.map { "https://i.ytimg.com/vi/\($0)/mqdefault.jpg" }
    }

    /// The page is read once; the sheet can be answered before that ends.
    func open(_ store: PrismStore) async {
        guard offer == nil, task == nil else { return }
        problem = nil
        reading = true
        let url = url
        // "Change quality" of a video behind a sign-in: the browser may still have it. One from a private
        // tab, or that isn't known not to be from one, goes without.
        if let id = replaces, store.item(id)?.fromPrivateTab == false { session = await BrowserModel.signIn(for: url) }
        guard task == nil else { return }
        let session = session
        let t = Task { try await store.ready().videoOpen(pageUrl: url, session: session) }
        task = t
        defer {
            task = nil
            reading = false
        }
        do {
            let o = try await t.value
            guard !Task.isCancelled else { return }
            take(o, store.settings)
        } catch {
            if !Task.isCancelled, !(error is CancellationError) { problem = Problem(error) }
        }
    }

    func take(_ o: VideoOffer, _ settings: AppSettings?) {
        offer = o
        to = o.duration ?? 0
        ownFolder = settings?.value(at: "video", "playlistFolder") as? Bool ?? true
        picked = Set(o.playlist.map(\.index))
        if o.playlist.isEmpty { quality = o.preferred ?? o.qualities.first?.id } else { quality = String(settings?.preferredHeight ?? 1080) }
    }

    func close() { task?.cancel() }

    // ----- what is offered

    var isPlaylist: Bool { offer.map { !$0.playlist.isEmpty } ?? false }
    var chosen: Quality? { offer?.qualities.first { $0.id == quality } }
    var isAudio: Bool { isPlaylist ? quality == "audio" : chosen?.audio ?? false }
    /// Live streams and protected videos can't be downloaded here.
    var stopped: String? {
        guard let o = offer else { return nil }
        if o.drm { return tk("This video is protected and can't be downloaded.") }
        if o.live { return tk("This is a live stream. It can be downloaded once it is over and stays on the page.") }
        if !isPlaylist, o.qualities.isEmpty { return tk("The page has no video Prism could download.") }
        return nil
    }

    /// The part of the whole, or nil.
    var part: (from: Double, to: Double)? {
        guard let d = offer?.duration, d > 0, from > 0.5 || to < d - 0.5 else { return nil }
        return (from, to)
    }

    /// Bytes, when known. A part takes its share.
    func size(_ q: Quality) -> UInt64? {
        guard let s = q.size else { return nil }
        guard let p = part, let d = offer?.duration, d > 0 else { return s }
        return UInt64(Double(s) * max(0, p.to - p.from) / d)
    }

    /// The first few of what the video has and one for the sound alone; `all` of them on request.
    nonisolated static func shown(_ all: [Quality], picked: String?, whole: Bool) -> [Quality] {
        let videos = all.filter { !$0.audio }
        var rows = videos
        if !whole, videos.count > 5 {
            let at = videos.firstIndex { $0.id == picked } ?? 0
            rows = Array(videos.prefix(max(4, min(at + 1, 7))))
        }
        let sound = all.first { $0.audio && $0.id == picked } ?? all.first { $0.audioFormat == "m4a" } ?? all.first(where: \.audio)
        return rows + [sound].compactMap { $0 }
    }

    /// Subtitles worth offering: all that people made, and of the machine's the original and the
    /// user's own language, not a hundred translations.
    nonisolated static func shown(_ all: [SubtitleOffer], own: [String]) -> [SubtitleOffer] {
        var seen: Set<String> = []
        let good = all.filter { !$0.auto } + all.filter { s in
            s.auto && (s.lang.hasSuffix("-orig") || own.contains { s.lang.lowercased() == $0 })
        }
        return good.filter { seen.insert($0.lang.replacingOccurrences(of: "-orig", with: "")).inserted }
    }

    // ----- the answer

    func answer(_ start: Start) throws -> VideoAnswer {
        if let stopped { throw Problem(stopped) }
        let o = offer
        var json: String?
        if let q = chosen {
            json = q.json
            // The core takes the language of the sound with the quality.
            if let language, var d = (try? JSONSerialization.jsonObject(with: Data(q.json.utf8))) as? [String: Any] {
                d["audioLang"] = language
                json = (try? JSONSerialization.data(withJSONObject: d)).flatMap { String(data: $0, encoding: .utf8) } ?? q.json
            }
        }
        let list = o?.playlist.filter { picked.contains($0.index) } ?? []
        if isPlaylist, list.isEmpty { throw Problem(tk("Pick at least one video.")) }
        let subs = part == nil && !isAudio && !subtitles.isEmpty
        let height = isPlaylist ? quality.flatMap(UInt32.init) : nil
        return VideoAnswer(
            pageUrl: url, title: o?.title ?? title, thumbnail: o?.thumbnail ?? picture, duration: o?.duration, quality: json, height: height,
            audio: isPlaylist && isAudio, audioFormat: nil, container: isAudio ? nil : container, embedSubtitles: subs ? embed : nil,
            writeSubtitles: subs ? !embed : nil,
            autoSubtitles: subs ? o?.subtitles.contains { $0.auto && subtitles.contains($0.lang) } : nil,
            subtitleLangs: subs ? subtitles.sorted() : [], partStart: part?.from, partEnd: part?.to, fileName: nil, saveDir: folder, conflict: nil,
            playlist: list, oneAtATime: oneAtATime && isPlaylist, playlistFolder: isPlaylist ? ownFolder : nil, start: start,
            wifiOnly: wifiOnly || data == .wait ? true : nil, session: session, replaces: replaces, overMobile: data == .over
        )
    }

    func add(_ start: Start, _ store: PrismStore) async throws -> Int {
        let items = try await store.ready().videoAdd(answer: answer(start))
        Slip.shared.started(items)
        return items.count
    }

    /// Only the subtitles that are picked, as files beside where the video would go.
    func addSubtitles(_ store: PrismStore) async throws -> Int {
        let core = try store.ready()
        var n = 0
        for s in offer?.subtitles ?? [] where subtitles.contains(s.lang) {
            guard let url = s.url, let ext = s.ext else { continue }
            let c = try await store.run { try $0.captureOpen(url: url, session: nil) }
            let name = [offer?.title ?? "video", s.lang.replacingOccurrences(of: "-orig", with: ""), ext].joined(separator: ".")
            _ = try await core.captureConfirm(answer: CaptureAnswer(
                id: c.id, fileName: name, saveDir: folder, category: nil, description: nil, start: .now, username: nil, password: nil,
                rememberDir: false, conflict: .rename, wifiOnly: nil, extract: nil
            ))
            n += 1
        }
        return n
    }
}

/// Subtitle languages, by their names in the app's language.
func languageName(_ code: String) -> String {
    let base = code.replacingOccurrences(of: "-orig", with: "")
    return Language.shared.locale.localizedString(forIdentifier: base).map { $0.prefix(1).uppercased() + $0.dropFirst() } ?? base
}

struct VideoFormView: View {
    @Bindable var form: VideoForm
    @State private var whole = false
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            if let o = form.offer {
                head(o)
                if let s = form.stopped { Note(icon: "warning", tone: .warning, text: t(key: s)) } else if form.isPlaylist { PlaylistPart(form: form, offer: o) } else { video(o) }
            } else if let p = form.problem {
                ProblemState(problem: p, can: [.openBrowser, .signIn]) { fix in
                    if fix == .openBrowser || fix == .signIn { toBrowser() } else { await form.open(store) }
                }
                if p.fix != .openBrowser, p.fix != .signIn {
                    ActionButton(t("Open the page"), icon: "globe", kind: .secondary, wide: true) { toBrowser() }
                }
            } else {
                reading
            }
        }
        .task { await form.open(store) }
        .onDisappear { form.close() }
    }

    private func toBrowser() {
        nav.closed()
        nav.openPage(form.url)
    }

    /// What it will look like, while the page is being read.
    private var reading: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 14) {
                Thumbnail(picture: form.picture, icon: "video", tint: "type-video", width: 112, height: 63)
                VStack(alignment: .leading, spacing: 4) {
                    Text(form.title ?? t("Finding the video…")).type(.strong).lineLimit(3)
                    Text(form.title == nil ? form.url : t("Finding the video…")).type(.caption).foregroundStyle(theme.text2).lineLimit(2).truncationMode(.middle)
                }
            }
            .accessibilityElement(children: .combine)
            ProgressBeam(fraction: nil)
            Text(t("You can start right away. Prism then picks the quality from Settings.")).type(.caption).foregroundStyle(theme.text2)
        }
    }

    private func head(_ o: VideoOffer) -> some View {
        HStack(alignment: .top, spacing: 14) {
            Thumbnail(picture: o.thumbnail ?? form.picture, icon: "video", tint: "type-video", width: 112, height: 63, duration: o.duration)
            VStack(alignment: .leading, spacing: 3) {
                Text(o.title).type(.strong).lineLimit(3)
                Text(Format.line(o.author, form.isPlaylist ? t("{count} videos", ["count": o.playlist.count]) : nil)).type(.caption).foregroundStyle(theme.text2).lineLimit(2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func video(_ o: VideoOffer) -> some View {
        let rows = VideoForm.shown(o.qualities, picked: form.quality, whole: whole)
        QualityPrism(title: t("Which quality?"), rows: rows.map { row($0) }, picked: form.quality) { form.quality = $0 }
        let hidden = o.qualities.filter { !$0.audio }.count - rows.filter { !$0.audio }.count
        if hidden > 0 { ActionButton(t("{count} more qualities", ["count": hidden]), kind: .ghost, small: true) { whole = true }.padding(.leading, 52).padding(.top, -8) }
        Fold(title: t("More options"), need: form.chosen.flatMap { form.size($0) }, open: $form.more) { VideoOptions(form: form, offer: o) }
    }

    private func row(_ q: Quality) -> QualityRow {
        // "1080p60 · HDR · AV1": the resolution is the name, the rest says more.
        let parts = q.label.components(separatedBy: " · ")
        let kind = q.subLabel.components(separatedBy: " · ").first
        return QualityRow(
            id: q.id, title: q.audio ? t("Audio only") : parts[0], note: Format.line(q.audio ? q.audioFormat?.uppercased() : kind, q.audio ? nil : parts.dropFirst().joined(separator: " · ")),
            size: form.size(q).map { t("about {size}", ["size": Format.bytes($0)]) } ?? ""
        )
    }
}

private struct VideoOptions: View {
    @Bindable var form: VideoForm
    let offer: VideoOffer
    @Environment(PrismStore.self) private var store
    @Environment(Navigation.self) private var nav
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        SwiftUI.Group {
            group(t("Format")) {
                Flow {
                    if form.isAudio {
                        ForEach(offer.qualities.filter(\.audio), id: \.id) { q in
                            Chip(q.audioFormat?.uppercased() ?? q.label, on: form.quality == q.id) { form.quality = q.id }
                        }
                    } else {
                        ForEach(["mp4", "mkv", "webm"], id: \.self) { c in
                            Chip(c == "webm" ? "WebM" : c.uppercased(), on: container == c) { form.container = c }
                        }
                    }
                }
            }
            if offer.audioLanguages.count > 1 {
                group(t("Audio language")) {
                    Flow {
                        ForEach(Array(offer.audioLanguages.enumerated()), id: \.element) { i, l in
                            Chip(i == 0 ? "\(languageName(l)) (\(t("original")))" : languageName(l), on: (form.language ?? offer.audioLanguages[0]) == l) {
                                form.language = i == 0 ? nil : l
                            }
                        }
                    }
                }
            }
            if let d = offer.duration, d > 5 { part(d) }
            if !form.isAudio { subtitles }
            if offer.pageUrl.contains("youtube.com") || offer.pageUrl.contains("youtu.be") { sponsors }
            VStack(spacing: 0) {
                FolderRow(folder: $form.folder, usual: t("By category"))
                RowLine()
                WhenRow(at: $form.at)
                RowLine()
                SwitchRow(title: t("Wi-Fi only"), icon: "wifi", on: $form.wifiOnly)
            }
        }
    }

    private var container: String { form.container ?? store.settings?.value(at: "video", "container") as? String ?? "mp4" }

    /// Straight in the stack of the form: stacks in stacks are measured again and again.
    @ViewBuilder private func group(_ title: String, @ViewBuilder _ content: () -> some View) -> some View {
        Text(title).type(.caption).foregroundStyle(theme.text2).accessibilityAddTraits(.isHeader).padding(.top, 4).padding(.bottom, -10)
        content()
    }

    private func part(_ d: Double) -> some View {
        group(t("Part of the video")) {
            // Whole seconds by hand: with a step iOS 26 draws a mark for each of them.
            ValueSlider(t("From"), value: Binding { form.from } set: { form.from = min($0.rounded(), form.to - 1) }, range: 0...d) { Format.clock($0) }
            ValueSlider(t("To"), value: Binding { form.to } set: { form.to = $0 > d - 0.5 ? d : max($0.rounded(), form.from + 1) }, range: 0...d) { Format.clock($0) }
            if form.part != nil {
                Text(t("A part is saved without subtitles, chapters and SponsorBlock — they follow the whole video’s timing.")).type(.caption).foregroundStyle(theme.text2)
            }
        }
    }

    @ViewBuilder private var subtitles: some View {
        let own = [Language.shared.code, "en"]
        let all = VideoForm.shown(offer.subtitles, own: own)
        group(t("Subtitles")) {
            if all.isEmpty {
                Text(t("This video has no subtitles.")).type(.body).foregroundStyle(theme.text2)
            } else {
                VStack(alignment: .leading, spacing: 12) {
                    Flow {
                        ForEach(all, id: \.lang) { s in
                            Chip(s.auto ? "\(languageName(s.lang)) (\(t("automatic")))" : languageName(s.lang), on: form.subtitles.contains(s.lang)) {
                                if form.subtitles.remove(s.lang) == nil { form.subtitles.insert(s.lang) }
                            }
                        }
                    }
                    if !form.subtitles.isEmpty {
                        Segments(t("Subtitles"), [.init(true, t("Into the video")), .init(false, t("As files"))], value: $form.embed)
                        if all.contains(where: { form.subtitles.contains($0.lang) && $0.url != nil && ["srt", "vtt", "ass", "ttml"].contains($0.ext ?? "") }) {
                            ActionButton(t("Only the subtitles"), icon: "subtitle", kind: .secondary, small: true) {
                                var n = 0
                                if await actions.attempt({ n = try await form.addSubtitles(store) }), n > 0 {
                                    actions.added(n)
                                    nav.closed()
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private var sponsors: some View {
        group("SponsorBlock") {
            VStack(alignment: .leading, spacing: 8) {
                Segments(
                    "SponsorBlock", [.init("off", t("Off")), .init("mark", t("Mark")), .init("remove", t("Cut out"))],
                    value: Binding { store.settings?.value(at: "video", "sponsorblock") as? String ?? "off" } set: { v in
                        Task { await actions.attempt { try await store.set("video.sponsorblock", .init(stringLiteral: v)) } }
                    }
                )
                Text(t("Sponsored parts, marked by other viewers. It holds for all videos.")).type(.caption).foregroundStyle(theme.text2)
            }
        }
    }
}

/// The videos of a playlist and one quality for all of them.
private struct PlaylistPart: View {
    @Bindable var form: VideoForm
    let offer: VideoOffer
    @Environment(\.theme) private var theme

    var body: some View {
        let rows = [("0", t("Best available")), ("2160", "4K"), ("1440", "1440p"), ("1080", "1080p"), ("720", "720p"), ("480", "480p"), ("audio", t("Audio only"))]
        SwiftUI.Group {
            VStack(alignment: .leading, spacing: 8) {
                Text(t("Quality for all")).type(.caption).foregroundStyle(theme.text2)
                Flow { ForEach(rows, id: \.0) { r in Chip(r.1, on: form.quality == r.0) { form.quality = r.0 } } }
                if form.quality != "audio", form.quality != "0" {
                    Text(t("A video that doesn't have it comes in the closest lower one.")).type(.caption).foregroundStyle(theme.text2)
                }
            }
            Card(padding: 0) {
                VStack(spacing: 0) {
                    SwitchRow(title: t("Own folder"), detail: offer.title, icon: "custom-folder", on: $form.ownFolder)
                    RowLine()
                    SwitchRow(title: t("One at a time"), icon: "queue", on: $form.oneAtATime)
                    RowLine()
                    FolderRow(folder: $form.folder, usual: t("By category"))
                    RowLine()
                    WhenRow(at: $form.at)
                    RowLine()
                    SwitchRow(title: t("Wi-Fi only"), icon: "wifi", on: $form.wifiOnly)
                }
                .padding(.horizontal, 16).padding(.vertical, 4)
            }
            PickedLine(picked: form.picked.count, of: offer.playlist.count) {
                form.picked = form.picked.count == offer.playlist.count ? [] : Set(offer.playlist.map(\.index))
            }
            LongList(offer.playlist, id: \.index) { v in
                PickRow(title: v.title ?? v.url, detail: Format.line("\(v.index).", v.duration.map { Format.clock($0) }), on: form.picked.contains(v.index)) {
                    Thumbnail(picture: v.thumbnail, icon: "video", tint: "type-video", width: 64, height: 36)
                } toggle: {
                    if form.picked.remove(v.index) == nil { form.picked.insert(v.index) }
                }
            }
        }
    }
}
