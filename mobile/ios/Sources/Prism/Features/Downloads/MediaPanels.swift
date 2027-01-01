import Photos
import PrismCore
import PrismShared
import SwiftUI

/// "Convert to…" for finished pictures, songs and videos. The work goes on after the sheet
/// closes; its course is in the detail of the download and among the files.
struct ConvertPanel: View {
    let paths: [String]
    /// Over a picture or a video nothing else shows that the work has begun.
    var tells = false
    let done: () -> Void
    @State private var target: String?
    @State private var fine = false
    /// A GIF of one video, of the part that is chosen here.
    @State private var clip = false
    /// nil: nobody knows how long the video is.
    @State private var part: ClipPart?
    /// The part that was chosen last, for a panel that is opened again.
    @SceneStorage("gif.part") private var kept = ""
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(Notices.self) private var notices
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        Panel(t("Convert to")) {
            Loading(id: paths) { try await inspect(paths, store) } content: { files in
                let file = files[0], targets = Self.targets(files, longest: longest)
                VStack(alignment: .leading, spacing: 16) {
                    MediaLine(file: file)
                    if targets.isEmpty {
                        Text(file.problem.map { t($0) } ?? t("This file can't be converted.")).type(.body).foregroundStyle(theme.text2)
                    } else {
                        Flow(spacing: 8) {
                            ForEach(targets, id: \.self) { x in Chip(x.uppercased(), on: target == x) { withAnimation(Moves.change(calm)) { choose(x, files) } } }
                        }
                        if clip {
                            if let now = part {
                                PartPicker(file: file, part: Binding { part ?? now } set: { (part, kept) = ($0, $0.kept(for: file.name)) }).transition(.opacity)
                            } else {
                                Text(t("From the first 10 seconds")).type(.label).foregroundStyle(theme.text2).transition(.opacity)
                            }
                        }
                        Toggle(isOn: $fine) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(t("High quality")).type(.body)
                                Text(t("A bigger file that takes longer")).type(.caption).foregroundStyle(theme.text2)
                            }
                        }
                        .toggleStyle(.prism)
                        Text(t("The original stays as it is.")).type(.caption).foregroundStyle(theme.text2)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } skeleton: { SkeletonRows(count: 2) }
        } footer: {
            ActionButton(clip ? t("Create GIF") : target.map { t("Convert to {format}", ["format": $0.uppercased()]) } ?? t("Convert"), icon: "convert", wide: true) {
                guard let target else { return }
                let (paths, fine, clip, start, end) = (paths, fine, clip, part?.start ?? 0, part?.end ?? ClipPart.first)
                if await actions.attempt({
                    try await store.media(paths) {
                        clip ? try $0.gif(path: paths[0], start: start, end: end, highQuality: fine) : try $0.convert(paths: paths, target: target, highQuality: fine)
                    }
                }) {
                    // The part stays kept: who looks at the GIF often makes it again, only a little longer.
                    dismiss.forSure()
                    done()
                    if tells { notices.say(clip ? t("Making a GIF") : t("Converting"), icon: "convert") }
                }
            }
            .disabled(target == nil)
        }
    }

    private var longest: Double { store.core?.gifLongest() ?? 60 }

    private func choose(_ x: String, _ files: [MediaFile]) {
        target = x
        clip = x == "gif" && files.count == 1 && files[0].kind == .video
        // Chosen once, the part stays while other formats are looked at.
        if clip, part == nil, let length = files[0].duration, length > 0 {
            var new = ClipPart(of: length, longest: longest)
            new.take(kept, for: files[0].name)
            part = new
        }
    }

    /// From one video a part can be chosen; of several each has to be short enough by itself, and known to be.
    nonisolated static func targets(_ files: [MediaFile], longest: Double) -> [String] {
        let short = files.count == 1 || files.allSatisfy { f in f.duration.map { $0 > 0 && $0 <= longest } ?? false }
        return (files.first?.targets ?? []).filter { $0 != "gif" || short }
    }
}

/// "Make smaller": for the limit of some service, or under a size of one's own.
struct ShrinkPanel: View {
    let path: String
    /// As in `ConvertPanel`.
    var tells = false
    let done: () -> Void

    /// The same presets as on the PC (app/src/lib/media.ts).
    private enum Aim: String, CaseIterable {
        case discord, email, whatsapp, own
        var megabytes: Double? {
            switch self {
            case .discord: 20
            case .email: 25
            case .whatsapp: 16
            case .own: nil
            }
        }
        var name: String {
            switch self {
            case .discord: "Discord"
            case .email: t("E-mail")
            case .whatsapp: "WhatsApp"
            case .own: t("Custom size")
            }
        }
    }

    @State private var aim = Aim.discord
    @State private var own = 10.0
    @State private var plan: ShrinkPlan?
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(Notices.self) private var notices
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    private var bytes: UInt64 { UInt64((aim.megabytes ?? own) * 1_048_576) }

    var body: some View {
        Panel(t("Make smaller")) {
            Loading(id: path) { try await inspect([path], store)[0] } content: { file in
                VStack(alignment: .leading, spacing: 16) {
                    MediaLine(file: file)
                    Flow(spacing: 8) {
                        ForEach(Aim.allCases, id: \.self) { a in
                            Chip(a.megabytes.map { "\(a.name) · \(Int($0)) MB" } ?? a.name, on: aim == a) { aim = a }
                        }
                    }
                    if aim == .own {
                        ValueSlider(t("Size at most"), value: Binding { own } set: { own = $0.rounded() }, range: 1...most(file)) { "\(Int($0)) MB" }
                    }
                    if let plan { outcome(plan) }
                }
                .task(id: bytes) {
                    let want = bytes
                    plan = try? await store.run { $0.shrinkPlan(file: file, targetBytes: want) }
                }
            } skeleton: { SkeletonRows(count: 2) }
        } footer: {
            ActionButton(t("Make smaller"), icon: "shrink", wide: true) {
                let (path, want, label) = (path, bytes, aim == .own ? t("smaller") : aim.name)
                if await actions.attempt({ try await store.media([path]) { try $0.shrink(paths: [path], targetBytes: want, label: label) } }) {
                    dismiss.forSure()
                    done()
                    if tells { notices.say(t("Making smaller"), icon: "convert") }
                }
            }
            .disabled(plan?.possible != true)
        }
    }

    private func most(_ f: MediaFile) -> Double { max(2, min(2000, (Double(f.size) / 1_048_576).rounded(.down))) }

    @ViewBuilder private func outcome(_ p: ShrinkPlan) -> some View {
        if p.possible {
            let size = p.size.map { t("about {size}", ["size": Format.bytes($0)]) }
            let area = p.width.flatMap { w in p.height.map { "\(w) × \($0)" } }
            Note(icon: "check", tone: .success, text: Format.line(size ?? t("It will fit."), area))
        } else {
            Note(icon: "info", tone: .warning, text: p.problem.map { t($0) } ?? t("This file can't be made smaller."))
        }
    }
}

/// Never without any.
private func inspect(_ paths: [String], _ store: PrismStore) async throws -> [MediaFile] {
    guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
    let files = await core.mediaInspect(paths: paths)
    guard !files.isEmpty else { throw Problem(tk("The file can't be read.")) }
    return files
}

private struct MediaLine: View {
    let file: MediaFile
    @Environment(\.theme) private var theme
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(file.name).type(.strong).lineLimit(2).truncationMode(.middle)
            Text(Format.line(
                Format.bytes(file.size), file.width.flatMap { w in file.height.map { "\(w) × \($0)" } }, file.duration.map { Format.clock($0) }
            ))
            .type(.caption, digits: true).foregroundStyle(theme.text2)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Work with files that belongs to a download: converting, making smaller.
struct MediaJobRow: View {
    let job: MediaJob
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 6) {
                Text(title).type(.label)
                switch job.state {
                case .queued, .preparing, .running: ProgressBeam(fraction: job.state == .running ? job.progress : nil)
                case .failed: Text(job.problem.map { t($0) } ?? t("Something went wrong")).type(.caption).foregroundStyle(theme.danger)
                case .done, .cancelled: Text(result).type(.caption, digits: true).foregroundStyle(theme.text2).lineLimit(2).truncationMode(.middle)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 0) {
                if job.state == .done, let out = job.output {
                    ShareLink(item: URL(fileURLWithPath: out)) { IconPlate(icon: "share-up", kind: .accent) }.accessibilityLabel(t("Share"))
                }
                MediaJobCross(job: job)
            }
        }
        .frame(minHeight: 52)
    }

    private var title: String {
        let ext = job.output.map { ($0 as NSString).pathExtension.uppercased() } ?? ""
        return switch (job.op, job.state) {
        case (_, .cancelled): t("Cancelled")
        // What was to be done; why it wasn't stands under it.
        case ("shrink", .failed): t("Make smaller")
        case ("gif", .failed): t("Create GIF")
        case (_, .failed): ext.isEmpty ? t("Convert") : t("Convert to {format}", ["format": ext])
        case ("gif", .queued), ("gif", .preparing), ("gif", .running): t("Making a GIF")
        case ("shrink", .done): t("Made smaller")
        case ("shrink", _): t("Making it smaller…")
        case (_, .done): ext.isEmpty ? t("Converted") : t("Converted to {format}", ["format": ext])
        default: t("Converting…")
        }
    }

    private var result: String {
        let name = job.output.map { ($0 as NSString).lastPathComponent }
        return Format.line(name, job.after.map { Format.bytes($0) })
    }
}

/// Stops what runs, and takes away what doesn't.
struct MediaJobCross: View {
    let job: MediaJob
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.calm) private var calm
    /// When a row has gone the last time, by the clock of the touches: the next one moves up under the
    /// finger, and the second tap of two isn't for that one.
    private static var gone = -TimeInterval.infinity

    var body: some View {
        IconButton("close", job.runs ? t("Cancel: {name}", ["name": job.name]) : t("Hide: {name}", ["name": job.name]), kind: .bare, size: 20) {
            // When the finger came, not when the app got to it. VoiceOver has none.
            let now = ProcessInfo.processInfo.systemUptime
            let came = Finger.last.flatMap { (0...2).contains(now - $0.down) ? $0.down : nil } ?? now
            guard came > Self.gone + 0.35 else { return }
            await actions.attempt {
                if job.runs { try await store.run { $0.mediaCancel(id: job.id) } } else { try await store.dismiss([job.id], Moves.change(calm)) }
            }
            Self.gone = ProcessInfo.processInfo.systemUptime
        }
        .accessibilityIdentifier("job.close")
    }
}

extension MediaJob {
    nonisolated var runs: Bool { state == .queued || state == .preparing || state == .running }
}

/// Finished pictures and videos into the Photos app. Prism only adds; it never sees what is there.
nonisolated enum PhotoSaver {
    static func takes(_ i: Item) -> Bool {
        i.status == .completed && ["type-image", "type-video"].contains(i.tint)
            && ["jpg", "jpeg", "png", "heic", "heif", "gif", "webp", "tif", "tiff", "mp4", "mov", "m4v"].contains((i.fileName as NSString).pathExtension.lowercased())
    }

    static func save(_ file: URL, video: Bool) async throws {
        guard await PHPhotoLibrary.requestAuthorization(for: .addOnly) == .authorized else {
            throw Problem(tk("Prism isn't allowed to add to Photos. Turn it on in the iPhone's Settings."), fix: .networkSettings)
        }
        do {
            try await PHPhotoLibrary.shared().performChanges {
                let new = PHAssetCreationRequest.forAsset()
                new.addResource(with: video ? .video : .photo, fileURL: file, options: nil)
            }
        } catch {
            throw Problem(tk("Photos doesn't take this file."), detail: String(describing: error))
        }
    }
}

/// A short remark in a sheet: what will happen, or why something can't be.
struct Note: View {
    var icon = "info"
    var tone = Tone.info
    let text: String
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Icon(icon, size: 18).foregroundStyle(theme.tone(tone))
            Text(text).type(.caption).foregroundStyle(theme.text2).frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
        .background(theme.tone(tone).opacity(0.1), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .accessibilityElement(children: .combine)
    }
}

/// Things one after another on as many lines as they need.
struct Flow: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let lines = lines(proposal.width ?? .infinity, subviews)
        return CGSize(width: proposal.width ?? lines.map(\.width).max() ?? 0, height: lines.map(\.height).reduce(0, +) + spacing * CGFloat(max(0, lines.count - 1)))
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for line in lines(bounds.width, subviews) {
            var x = bounds.minX
            for (i, size) in line.items {
                subviews[i].place(at: CGPoint(x: x, y: y + (line.height - size.height) / 2), proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
            y += line.height + spacing
        }
    }

    private struct Line {
        var items: [(Int, CGSize)] = []
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func lines(_ width: CGFloat, _ subviews: Subviews) -> [Line] {
        var all = [Line()]
        for (i, v) in subviews.enumerated() {
            var size = v.sizeThatFits(.unspecified)
            size.width = min(size.width, width)
            let more = all[all.count - 1].items.isEmpty ? 0 : spacing
            if all[all.count - 1].width + more + size.width > width, !all[all.count - 1].items.isEmpty { all.append(Line()) }
            let at = all.count - 1
            all[at].width += (all[at].items.isEmpty ? 0 : spacing) + size.width
            all[at].height = max(all[at].height, size.height)
            all[at].items.append((i, size))
        }
        return all
    }
}
