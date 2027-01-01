#if DEBUG || PRISM_GALLERY
import Foundation
import PrismCore

// Made-up downloads for previews, tests and the gallery. The app itself never shows any of it,
// and a release build doesn't contain it.

nonisolated enum Sample {
    static func item(
        _ id: String, _ name: String, kind: ItemKind = .http, status: Status = .downloading, size: UInt64? = 27 << 20, done: UInt64 = 0,
        icon: String = "file", tint: String = "type-other", hold: Hold? = nil, error: CoreText? = nil, fix: Fix = .none, media: Media? = nil,
        added: Int64 = 0
    ) -> Item {
        Item(
            id: id, kind: kind, url: "https://example.com/\(name)", host: "example.com", fileName: name, path: "/nowhere/\(name)", saveDir: "/nowhere",
            size: size, downloaded: done, status: status, hold: hold, error: error, errorDetail: nil, fix: fix, category: "", queueId: nil,
            description: "", referer: nil, addedAt: added, finishedAt: status == .completed ? 1_766_000_000_000 : nil, resumable: true, connections: 8,
            speedLimit: 0, checksum: nil, trashed: false, position: 0, pinned: false, wifiOnly: false, media: media, archive: nil, extractable: false,
            icon: icon, tint: tint
        )
    }

    static func media(_ title: String, quality: String) -> Media {
        Media(title: title, thumbnail: nil, duration: 754, quality: quality, site: "YouTube", pageUrl: nil, playlistIndex: nil, partStart: nil, partEnd: nil)
    }

    static func progress(_ i: Item, _ fraction: Double, speed: UInt64) -> Progress {
        let size = i.size ?? 0
        let done = UInt64(Double(size) * fraction)
        return Progress(
            id: i.id, status: i.status, downloaded: done, size: i.size, speed: speed, etaSecs: speed > 0 ? (size - done) / speed : nil,
            connections: 8, detail: nil, fraction: fraction
        )
    }

    static let running: [Item] = [
        item("a", "ubuntu-26.04-desktop-amd64.iso", size: 5_900 << 20, icon: "file-archive", tint: "type-archive", added: 9),
        item("b", "Severní moře.mp4", kind: .video, size: 412 << 20, icon: "video", tint: "type-video", media: media("Severní moře: plavba na sever", quality: "1080p"), added: 8),
        item("c", "big-buck-bunny.torrent", kind: .torrent, size: 891 << 20, icon: "torrent", tint: "type-archive", added: 7),
    ]
    static let rest: [Item] = [
        item("d", "Výroční zpráva 2026.pdf", status: .completed, size: 4 << 20, done: 4 << 20, icon: "file-pdf", tint: "type-document", added: 6),
        item("e", "podcast-218.mp3", status: .paused, size: 88 << 20, done: 31 << 20, icon: "file-audio", tint: "type-audio", added: 5),
        item("f", "Dovolena.zip", status: .queued, size: 1_400 << 20, icon: "file-archive", tint: "type-archive", hold: .wifi, added: 4),
        item(
            "g", "instalace.dmg", status: .failed, size: 230 << 20, done: 12 << 20, icon: "file-exe", tint: "type-program",
            error: CoreText(key: "The page didn't answer in time.", args: [:], count: nil), fix: .retry, added: 3
        ),
    ]

    /// A list long enough to scroll. isim lays every row out again and again, so not longer.
    static let many: [Item] = (0..<14).map {
        item("m\($0)", "Fotka \($0 + 1).jpg", status: .completed, size: 3 << 20, done: 3 << 20, icon: "file-image", tint: "type-image", added: -Int64($0))
    }

    @MainActor static var long: PrismStore {
        let one = progress(running[0], 0.62, speed: 6_200_000)
        return .showing(
            items: [running[0]] + many, progress: [one],
            activity: Activity(
                downloading: 1, queued: 0, waiting: 0, seeding: 0, speed: 6_200_000, uploadSpeed: 0, done: 3_600 << 20, total: 5_900 << 20, etaSecs: 370,
                single: nil, needsBackground: true
            )
        )
    }

    @MainActor static var busy: PrismStore {
        let parts = [progress(running[0], 0.62, speed: 6_200_000), progress(running[1], 0.34, speed: 2_900_000), progress(running[2], 0.12, speed: 700_000)]
        return .showing(
            items: running + rest, progress: parts,
            activity: Activity(
                downloading: 3, queued: 1, waiting: 1, seeding: 0, speed: 9_800_000, uploadSpeed: 0, done: 4_100 << 20, total: 7_200 << 20, etaSecs: 340,
                single: nil, needsBackground: true
            )
        )
    }

    @MainActor static var idle: PrismStore { .showing(items: rest) }
    @MainActor static var empty: PrismStore { .showing(items: []) }
}

nonisolated extension AppSettings {
    static var preview: AppSettings {
        AppSettings(
            theme: .system, accent: "prism", customAccent: "", savedColors: [], compactRows: false, motion: .system, glass: true, lightweight: false,
            uiScale: 100, showCategories: true, language: "", onboardingDone: true, notifications: true, confirmDelete: true, useTrash: true,
            askBeforeDownload: true, showCompletion: false, clipboardWatch: false, clipboardAsk: true, downloadDir: "/nowhere", speedLimiter: false,
            speedLimit: 5 << 20, speedPresets: [10 << 20, 2 << 20, 256 << 10], preferredHeight: 1080, videoButton: true, videoButtonStyle: "full",
            sounds: PrismCore.Sounds(
                enabled: true, onComplete: true, onFailed: true, onQueueDone: true, onAdded: false, volume: 0.6, completeSound: "", customComplete: "",
                customFailed: "", customQueue: "", customAdded: ""
            ),
            mobile: Mobile(
                network: NetworkSettings(policy: .ask, askAboveMb: 100, roaming: false, torrentsWifiOnly: true),
                battery: BatterySettings(pauseBelow: 15, chargingOnly: false, saver: .continue, keepScreenOn: false),
                background: BackgroundSettings(mode: .auto, liveActivity: true),
                notify: NotifySettings(progress: true, completed: true, failed: true, waiting: true, queue: true, send: true, hideNames: false),
                browser: BrowserSettings(
                    searchEngine: "google", customSearch: "", suggestions: true, home: "", restoreTabs: true, history: true, closePrivate: false,
                    desktopSite: false, blockPopups: true, blockAds: true, captureDownloads: true
                ),
                tube: TubeSettings(
                    qualityWifi: 1080, qualityMobile: 480, background: true, pip: true, captions: false, captionsLanguage: "", autoCaptions: false,
                    autoplay: true, region: "", language: "", history: true, searchHistory: true, skipSponsors: false
                ),
                player: PlayerSettings(swipe: true, skipSecs: 10, holdSpeed: 2, remember: true, background: true),
                haptics: true, saveToGallery: .off, seedOnPower: true, verboseLog: false, startedBefore: true
            ),
            json: "{}"
        )
    }
}
#endif
