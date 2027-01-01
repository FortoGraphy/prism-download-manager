import AVFoundation
import PrismCore
import PrismShared
import SwiftUI
import UniformTypeIdentifiers
import UserNotifications

/// The four moments with a sound, as the core names them in `Event.playSound`.
nonisolated enum SoundKind: String, CaseIterable, Sendable {
    case complete, failed, queue, added

    /// The setting with the user's own file.
    var custom: String {
        switch self {
        case .complete: "sounds.customComplete"
        case .failed: "sounds.customFailed"
        case .queue: "sounds.customQueue"
        case .added: "sounds.customAdded"
        }
    }
}

/// Prism's sounds, the same as on the PC, and the user's own.
final class Sounds {
    static let shared = Sounds()

    nonisolated static let all: [(id: String, name: String)] = [
        ("classic", tk("Classic")), ("prism", "Prism"), ("pop", tk("Pop")), ("kalimba", tk("Kalimba")), ("snap", tk("Snap")), ("cascade", tk("Cascade")),
        ("glide", tk("Glide")), ("harp", tk("Harp")), ("droplet", tk("Droplet")), ("music-box", tk("Music box")), ("sparkle", tk("Sparkle")),
    ]
    /// What a sound of one's own can be, and how long and big.
    static let types: [UTType] = [.wav, .mp3, .mpeg4Audio, .aiff, .audio]
    nonisolated static let longest: TimeInterval = 5
    nonisolated static let biggest = 30 << 20
    /// The user's sounds, by the moment they are for.
    nonisolated static let folder = Folders.data.appendingPathComponent("Sounds", isDirectory: true)

    private var player: AVAudioPlayer?
    private var ending: Task<Void, Never>?

    /// The core decides whether something is to be heard; here it only sounds, and only on the
    /// screen: elsewhere it is the notification's.
    func play(_ kind: String, _ s: PrismCore.Sounds?) {
        guard let kind = SoundKind(rawValue: kind), UIApplication.shared.applicationState == .active else { return }
        start(Self.file(kind, s), volume: s.map { Double($0.volume) } ?? 1)
    }

    /// The one just picked, or the volume just set.
    func preview(_ file: URL? = nil, volume: Double) { start(file ?? Self.builtIn("complete"), volume: volume) }

    nonisolated static func file(_ kind: SoundKind, _ s: PrismCore.Sounds?) -> URL? {
        let own = switch kind {
        case .complete: s?.completeSound == "custom" ? s?.customComplete ?? "" : ""
        case .failed: s?.customFailed ?? ""
        case .queue: s?.customQueue ?? ""
        case .added: s?.customAdded ?? ""
        }
        if !own.isEmpty, let here = current(own) { return here }
        return switch kind {
        case .complete: builtIn(name(s?.completeSound ?? ""))
        case .failed: builtIn("failed")
        case .queue: builtIn("queue")
        case .added: builtIn("complete-pop")
        }
    }

    /// The app's folder has another name after an update, so only the file's name is looked for.
    nonisolated static func current(_ path: String) -> URL? {
        let here = folder.appendingPathComponent((path as NSString).lastPathComponent)
        return FileManager.default.fileExists(atPath: here.path) ? here : nil
    }

    nonisolated static func name(_ id: String) -> String { id != "classic" && all.contains { $0.id == id } ? "complete-" + id : "complete" }
    nonisolated static func builtIn(_ name: String) -> URL? { AppFiles.url("Sounds/\(name).wav") }

    /// The sound of a notification at one of the moments; nil when the settings keep it quiet. The
    /// system plays it from the app's Library/Sounds and knows only WAV, AIFF and CAF.
    nonisolated static func notification(_ kind: SoundKind, _ s: PrismCore.Sounds?) -> UNNotificationSound? {
        guard let s else { return .default }
        let on = switch kind {
        case .complete: s.onComplete
        case .failed: s.onFailed
        case .queue: s.onQueueDone
        case .added: s.onAdded
        }
        guard s.enabled, on else { return nil }
        guard let from = file(kind, s), ["wav", "aif", "aiff", "caf"].contains(from.pathExtension.lowercased()),
              let library = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask).first else { return .default }
        let to = library.appendingPathComponent("Sounds/" + from.lastPathComponent)
        if !FileManager.default.fileExists(atPath: to.path) {
            do {
                try FileManager.default.createDirectory(at: to.deletingLastPathComponent(), withIntermediateDirectories: true)
                try FileManager.default.copyItem(at: from, to: to)
            } catch { return .default }
        }
        return UNNotificationSound(named: UNNotificationSoundName(to.lastPathComponent))
    }

    private func start(_ file: URL?, volume: Double) {
        ending?.cancel()
        guard let file else { return }
        // Next to other apps' music, and quiet with the phone's own switch.
        // Not while something plays in Prism: it would then stop when the phone is locked.
        if !Player.shared.isOn { try? AVAudioSession.sharedInstance().setCategory(.ambient, options: .mixWithOthers) }
        guard let p = try? AVAudioPlayer(contentsOf: file) else { return appLog(level: "warn", message: "a sound can't be played") }
        p.volume = Float(min(1, max(0, volume)))
        player = p
        p.play()
        ending = Task {
            try? await Task.sleep(for: .seconds(Self.longest))
            if !Task.isCancelled, player === p { p.setVolume(0, fadeDuration: 0.3) }
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled, player === p else { return }
            player = nil
            // Otherwise the sound of the phone stays on for nothing.
            if !Player.shared.isOn { AudioSession.free() }
        }
    }

    /// A copy of the user's file, checked that it plays. The old one of the same moment goes.
    nonisolated static func take(_ from: URL, for kind: SoundKind) throws -> URL {
        let open = from.startAccessingSecurityScopedResource()
        defer { if open { from.stopAccessingSecurityScopedResource() } }
        let size = try from.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
        guard size <= biggest else { throw Problem(tk("This file is too big for a sound. Choose one under 30 MB.")) }
        let files = FileManager.default
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        let ext = from.pathExtension.isEmpty ? "wav" : from.pathExtension.lowercased()
        let new = folder.appendingPathComponent("\(kind.rawValue)-\(UUID().uuidString.prefix(8)).\(ext)")
        try files.copyItem(at: from, to: new)
        guard let p = try? AVAudioPlayer(contentsOf: new), p.duration > 0 else {
            try? files.removeItem(at: new)
            throw Problem(tk("This file can't be played as a sound."))
        }
        for old in (try? files.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        where old.lastPathComponent.hasPrefix(kind.rawValue + "-") && old.lastPathComponent != new.lastPathComponent { try? files.removeItem(at: old) }
        return new
    }
}

/// Which sound plays at a moment.
struct SoundRow: View {
    let row: SettingsRow
    let kind: SoundKind
    let values: Values
    @State private var open = false

    var body: some View {
        GoRow(title: t(key: row.title), hint: row.said, value: SoundPanel.name(kind, values)) { open = true }
            .sheet(isPresented: $open) { SoundPanel(title: t(key: row.title), kind: kind) }
    }
}

private struct SoundPanel: View {
    let title: String
    let kind: SoundKind
    @State private var picking = false
    @State private var problem: Problem?
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    static func name(_ kind: SoundKind, _ v: Values) -> String {
        if isOwn(kind, v) { return t("Your own file") }
        guard kind == .complete else { return t("Prism's sound") }
        let id = v.text("sounds.completeSound")
        return t(key: Sounds.all.first { $0.id == id }?.name ?? "Classic")
    }

    static func isOwn(_ kind: SoundKind, _ v: Values) -> Bool {
        !v.text(kind.custom).isEmpty && (kind != .complete || v.text("sounds.completeSound") == "custom") && Sounds.current(v.text(kind.custom)) != nil
    }

    var body: some View {
        let v = SettingsDesk.shared.values(store.settings)
        let own = Self.isOwn(kind, v)
        let volume = v.number("sounds.volume")
        Panel(title, height: kind == .complete ? .tall : .fit) {
            VStack(spacing: 0) {
                if kind == .complete {
                    ForEach(Sounds.all, id: \.id) { s in
                        row(t(key: s.name), on: !own && (v.text("sounds.completeSound") == s.id || s.id == "classic" && Self.name(kind, v) == t("Classic"))) {
                            Sounds.shared.preview(Sounds.builtIn(Sounds.name(s.id)), volume: volume)
                            set("sounds.completeSound", .text(s.id))
                        }
                    }
                } else {
                    row(t("Prism's sound"), on: !own) {
                        Sounds.shared.preview(Sounds.file(kind, nil), volume: volume)
                        set(kind.custom, .text(""))
                    }
                }
                if let mine = Sounds.current(v.text(kind.custom)) {
                    row(t("Your own file"), on: own) {
                        Sounds.shared.preview(mine, volume: volume)
                        if kind == .complete { set("sounds.completeSound", .text("custom")) }
                    }
                }
            }
            if let problem { Text(t(problem.text)).type(.caption).foregroundStyle(theme.danger) }
            ActionButton(t("Choose a file…"), icon: "folder", kind: .secondary, small: true) { picking = true }
            Text(t("A file of your own plays up to 5 seconds.")).type(.caption).foregroundStyle(theme.text2)
        }
        .fileImporter(isPresented: $picking, allowedContentTypes: Sounds.types) { result in
            Task { await take(result) }
        }
    }

    private func take(_ result: Result<URL, any Error>) async {
        do {
            let from = try result.get()
            let kind = kind
            let new = try await Task.detached(priority: .userInitiated) { try Sounds.take(from, for: kind) }.value
            try await store.set(kind.custom, .text(new.path))
            if kind == .complete { try await store.set("sounds.completeSound", .text("custom")) }
            problem = nil
            Sounds.shared.preview(new, volume: SettingsDesk.shared.values(store.settings).number("sounds.volume"))
        } catch { problem = Problem(error) }
    }

    private func set(_ path: String, _ value: SettingValue) { SettingsDesk.shared.set(path, value, actions) }

    private func row(_ name: String, on: Bool, pick: @escaping () -> Void) -> some View {
        Button(action: pick) {
            HStack(spacing: 12) {
                Icon("sound", size: 20).foregroundStyle(on ? theme.accent : theme.text3)
                Text(name).type(on ? .strong : .body).frame(maxWidth: .infinity, alignment: .leading)
                if on { Icon("check", size: 20).foregroundStyle(theme.accent) }
            }
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.99))
        .accessibilityElement()
        .accessibilityLabel(name)
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }
}
