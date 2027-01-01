import PrismCore
import PrismShared
import SwiftUI
import UniformTypeIdentifiers

/// Quality, speed, sound, captions, the sleep timer and the rest, in one sheet.
struct PlayerOptions: View {
    enum Page: Hashable { case all, captions, speed, quality, sound, sleep }

    let player: Player
    @State private var page: Page
    private let first: Page
    @State private var adding = false
    @AppStorage("captionSize") private var captionSize = 1.0
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    init(player: Player, first: Page) {
        self.player = player
        self.first = first
        _page = State(initialValue: first)
    }

    var body: some View {
        Panel(title) {
            VStack(alignment: .leading, spacing: 0) {
                if page != first {
                    Button { withAnimation(Moves.quick(calm)) { page = first } } label: {
                        HStack(spacing: 8) {
                            Icon("chevron-left", size: 18)
                            Text(t("Back")).type(.label)
                        }
                        .foregroundStyle(theme.accent).frame(minHeight: 44).contentShape(Rectangle())
                    }
                    .buttonStyle(PressStyle())
                }
                switch page {
                case .all: Part { all }
                case .captions: Part { captions }
                case .speed: Part { speed }
                case .quality: Part { qualities }
                case .sound: Part { sounds }
                case .sleep: Part { sleep }
                }
            }
        }
        .fileImporter(isPresented: $adding, allowedContentTypes: Self.subtitleTypes) { take($0) }
    }

    private var title: String {
        switch page {
        case .all: t("Player options")
        case .captions: t("Captions")
        case .speed: t("Playback speed")
        case .quality: t("Quality")
        case .sound: t("Audio track")
        case .sleep: t("Sleep timer")
        }
    }

    // ----- the first page

    private var all: some View {
        VStack(spacing: 0) {
            if let p = player.playback, p.qualities.count > 1 { line("hdr", t("Quality"), Self.quality(player), .quality) }
            if !player.live { line("speed", t("Playback speed"), speedText(player.speed), .speed) }
            if player.hasPicture { line("subtitle", t("Captions"), captionName, .captions) }
            if player.sounds.count > 1 { line("sound", t("Audio track"), player.sounds[safe: player.sound] ?? "", .sound) }
            TimelineView(.periodic(from: .now, by: 1)) { _ in line("sleep", t("Sleep timer"), sleepText, .sleep) }
            if player.canFloat {
                action("picture-in-picture", t("Picture in picture")) {
                    dismiss.forSure()
                    // The sheet has to be gone, or the picture flies out from under it.
                    Task { try? await Task.sleep(for: .milliseconds(450)); player.pip.toggle() }
                }
            }
            if player.hasPicture {
                action("lock-closed", t("Lock the screen against touches")) {
                    dismiss.forSure()
                    player.locked = true
                }
            }
        }
    }

    private func line(_ icon: String, _ name: String, _ value: String, _ to: Page) -> some View {
        Button { withAnimation(Moves.quick(calm)) { page = to } } label: {
            HStack(spacing: 14) {
                Icon(icon, size: 22).foregroundStyle(theme.text2)
                Text(name).type(.body).frame(maxWidth: .infinity, alignment: .leading)
                Text(value).type(.label, digits: true).foregroundStyle(theme.text2).lineLimit(1)
                Chevron()
            }
            .frame(minHeight: 54)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .overlay(alignment: .bottom) { Hairline().padding(.leading, 36) }
        .accessibilityElement(children: .combine)
    }

    private func action(_ icon: String, _ name: String, _ run: @escaping () -> Void) -> some View {
        Button(action: run) {
            HStack(spacing: 14) {
                Icon(icon, size: 22).foregroundStyle(theme.text2)
                Text(name).type(.body).frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(minHeight: 54)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
    }

    private func choice(_ name: String, detail: String? = nil, on: Bool, _ run: @escaping () -> Void) -> some View {
        Button(action: run) {
            HStack(spacing: 14) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(name).type(on ? .strong : .body)
                    if let detail { Text(detail).type(.caption).foregroundStyle(theme.text2) }
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                if on { Icon("check", size: 20).foregroundStyle(theme.accent) }
            }
            .frame(minHeight: 50)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }

    // ----- quality and sound

    static func quality(_ player: Player) -> String {
        guard let p = player.playback else { return "" }
        if let n = player.quality { return p.qualities[safe: n]?.label ?? "" }
        // What is really on the screen.
        let now = player.shape.map { "\(Int(min($0.width, $0.height)))p" } ?? p.qualities[safe: Int(p.preferred)]?.label
        return now.map { t("Automatic ({quality})", ["quality": $0]) } ?? t("Automatic")
    }

    @ViewBuilder private var qualities: some View {
        choice(t("Automatic"), detail: player.quality == nil ? Self.quality(player) : nil, on: player.quality == nil) { pick { player.choose(quality: nil) } }
        ForEach(Array((player.playback?.qualities ?? []).enumerated()), id: \.offset) { n, q in
            choice(q.label, detail: q.hdr ? "HDR" : nil, on: player.quality == n) { pick { player.choose(quality: n) } }
        }
    }

    private var sounds: some View {
        ForEach(Array(player.sounds.enumerated()), id: \.offset) { n, name in
            choice(name, on: player.sound == n) { pick { player.choose(sound: n) } }
        }
    }

    private func pick(_ run: () -> Void) {
        run()
        dismiss.forSure()
    }

    // ----- speed

    private var speed: some View {
        VStack(alignment: .leading, spacing: 16) {
            Flow(spacing: 8) {
                ForEach([0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 3], id: \.self) { s in
                    Chip(speedText(s), on: abs(player.speed - s) < 0.001) { player.set(speed: s) }
                }
            }
            ValueSlider(t("Speed"), value: Binding { player.speed } set: { player.set(speed: ($0 * 20).rounded() / 20) }, range: 0.25...4, step: 0.05) { speedText($0) }
        }
    }

    // ----- captions

    static let subtitleTypes: [UTType] = {
        let own = ["srt", "vtt", "ass", "ssa"].compactMap { UTType(filenameExtension: $0) }
        return own + [.plainText]
    }()

    private var captionName: String {
        switch player.caption {
        case .off: t("Off")
        case .online(let n): player.playback?.captions[safe: n].map(Self.name) ?? ""
        case .file(let path): (path as NSString).lastPathComponent
        case .inside(let n): player.insideCaptions[safe: n] ?? ""
        }
    }

    static func name(_ c: Caption) -> String {
        if let name = c.name, !name.isEmpty { return name }
        return language(c.language)
    }

    static func language(_ tag: String) -> String {
        let s = Language.shared.locale.localizedString(forIdentifier: tag) ?? tag
        return s.prefix(1).uppercased() + s.dropFirst()
    }

    private var captions: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            choice(t("Off"), on: player.caption == .off) { pick { player.choose(caption: .off) } }
            ForEach(Array(player.insideCaptions.enumerated()), id: \.offset) { n, name in
                choice(name, detail: t("In the video"), on: player.caption == .inside(n)) { pick { player.choose(caption: .inside(n)) } }
            }
            ForEach(player.subtitleFiles, id: \.path) { f in
                choice(f.language.map(Self.language) ?? (f.path as NSString).lastPathComponent, detail: (f.path as NSString).lastPathComponent, on: player.caption == .file(f.path)) {
                    pick { player.choose(caption: .file(f.path)) }
                }
            }
            ForEach(Array((player.playback?.captions ?? []).enumerated()), id: \.offset) { n, c in
                choice(Self.name(c), detail: c.auto ? t("Made automatically") : nil, on: player.caption == .online(n)) { pick { player.choose(caption: .online(n)) } }
            }
            action("plus", t("Add a subtitle file")) { adding = true }
            if player.caption != .off {
                Text(t("Size")).type(.label).foregroundStyle(theme.text2).padding(.top, 14).padding(.bottom, 8)
                Segments(t("Size"), [.init(0.8, t("Small")), .init(1.0, t("Medium")), .init(1.3, t("Large"))], value: $captionSize)
            }
        }
    }

    /// Another app's file is copied: its permission ends with this moment.
    private func take(_ picked: Result<URL, any Error>) {
        guard case .success(let url) = picked else { return }
        Task {
            do {
                let copy = try await Task.detached(priority: .userInitiated) { try Folders.keep(url) }.value
                player.add(subtitles: copy.path)
                dismiss.forSure()
            } catch {
                player.notices.fail(Problem(tk("The file can't be read."), detail: String(describing: error)))
            }
        }
    }

    // ----- the sleep timer

    private var sleepText: String {
        switch player.sleep {
        case nil: t("Off")
        case .end: t("At the end of this one")
        case .at(let date): t("In {time}", ["time": Format.clock(max(0, date.timeIntervalSinceNow))])
        }
    }

    @ViewBuilder private var sleep: some View {
        choice(t("Off"), on: player.sleep == nil) { pick { player.set(sleep: nil) } }
        ForEach([10, 20, 30, 45, 60, 90], id: \.self) { m in
            choice(t("{count} minutes", ["count": m]), on: false) { pick { player.set(sleep: .at(Date().addingTimeInterval(Double(m) * 60))) } }
        }
        if !player.live { choice(t("At the end of this one"), on: player.sleep == .end) { pick { player.set(sleep: .end) } } }
    }
}

extension Array {
    /// nil instead of a crash.
    nonisolated subscript(safe n: Int) -> Element? { indices.contains(n) ? self[n] : nil }
}
