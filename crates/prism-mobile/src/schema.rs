//! The Settings screen as data: sections, groups and rows, the same on Android and iOS.
//!
//! Titles and hints of the rows are the desktop's (`SettingsSheet.tsx`), so whoever knows Prism on
//! a PC knows them; the sections are put together for a phone, in four named blocks. A row's `path` is where its value lives in
//! [`crate::settings::AppSettings::json`]; the apps draw the row by its [`RowKind`] and write the
//! new value with `set_setting(path, json)`. Desktop settings that make no sense
//! on a phone aren't here.

/// A choice of a list or segmented control. `value` is JSON (`"\"rename\""`, `"1080"`).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Choice {
    pub value: String,
    pub title: String,
    /// The title is a name or a number, not a text to translate.
    pub verbatim: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum RowKind {
    /// `inverted`: on means `false` in the settings ("Liquid glass").
    Switch {
        inverted: bool,
    },
    /// A few short choices side by side.
    Segments {
        choices: Vec<Choice>,
    },
    /// A list to pick from.
    Choices {
        choices: Vec<Choice>,
    },
    /// A whole number with − and +. `unit` is a text after it ("s", "MB", "%").
    Number {
        min: i64,
        max: i64,
        step: i64,
        unit: Option<String>,
    },
    /// Bytes per second.
    Rate,
    /// Several rates (the quick limits).
    Rates,
    Slider {
        min: f64,
        max: f64,
        step: f64,
    },
    Text {
        placeholder: Option<String>,
        secret: bool,
    },
    /// A list of short texts; `secret` ones show as dots.
    Tags {
        placeholder: Option<String>,
        secret: bool,
    },
    Folder,
    /// The accent colours with a custom one.
    Accent,
    /// A sound of `kind` ("complete", "failed", "queue", "added") to pick and play.
    Sound {
        kind: String,
    },
    /// Something the app does: `action` is an id both apps know.
    Action {
        action: String,
    },
    /// Opens another screen.
    Screen {
        screen: String,
    },
    Link {
        url: String,
    },
    /// Read-only, the app fills it by `id` ("version", "ytdlp"…).
    Info {
        id: String,
    },
}

/// The row shows only while the value at `path` is one of `any_of` (JSON texts).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Condition {
    pub path: String,
    pub any_of: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Os {
    Any,
    Android,
    Ios,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Row {
    /// Empty for rows without a value.
    pub path: String,
    pub title: String,
    pub hint: Option<String>,
    pub kind: RowKind,
    pub show_if: Option<Condition>,
    /// For the advanced: shown after "More settings" of its group.
    pub advanced: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Group {
    pub title: Option<String>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub icon: String,
    /// One short line under the title: what is inside.
    pub hint: String,
    /// A new block of sections starts here.
    pub starts_block: bool,
    /// The title over that block.
    pub block: Option<String>,
    pub groups: Vec<Group>,
}

struct R(Row, Os);

fn row(path: &str, title: &str, kind: RowKind) -> R {
    R(
        Row {
            path: path.into(),
            title: title.into(),
            hint: None,
            kind,
            show_if: None,
            advanced: false,
        },
        Os::Any,
    )
}

impl R {
    fn hint(mut self, h: &str) -> Self {
        self.0.hint = Some(h.into());
        self
    }
    fn when(mut self, path: &str, any_of: &[&str]) -> Self {
        self.0.show_if = Some(Condition {
            path: path.into(),
            any_of: any_of.iter().map(|s| s.to_string()).collect(),
        });
        self
    }
    fn on(mut self, os: Os) -> Self {
        self.1 = os;
        self
    }
    fn more(mut self) -> Self {
        self.0.advanced = true;
        self
    }
}

fn switch(path: &str, title: &str) -> R {
    row(path, title, RowKind::Switch { inverted: false })
}
fn inverted(path: &str, title: &str) -> R {
    row(path, title, RowKind::Switch { inverted: true })
}
fn number(path: &str, title: &str, min: i64, max: i64, step: i64, unit: &str) -> R {
    row(
        path,
        title,
        RowKind::Number {
            min,
            max,
            step,
            unit: (!unit.is_empty()).then(|| unit.into()),
        },
    )
}
fn text(path: &str, title: &str, placeholder: &str) -> R {
    row(
        path,
        title,
        RowKind::Text {
            placeholder: (!placeholder.is_empty()).then(|| placeholder.into()),
            secret: false,
        },
    )
}
fn secret(path: &str, title: &str) -> R {
    row(
        path,
        title,
        RowKind::Text {
            placeholder: None,
            secret: true,
        },
    )
}
fn tags(path: &str, title: &str, placeholder: &str) -> R {
    row(
        path,
        title,
        RowKind::Tags {
            placeholder: (!placeholder.is_empty()).then(|| placeholder.into()),
            secret: false,
        },
    )
}
fn list(items: &[(&str, &str)]) -> Vec<Choice> {
    items
        .iter()
        .map(|(v, t)| Choice {
            value: (*v).into(),
            // "=1080p" is shown as it is.
            title: t.trim_start_matches('=').into(),
            verbatim: t.starts_with('='),
        })
        .collect()
}
fn segments(path: &str, title: &str, items: &[(&str, &str)]) -> R {
    row(
        path,
        title,
        RowKind::Segments {
            choices: list(items),
        },
    )
}
fn choices(path: &str, title: &str, items: &[(&str, &str)]) -> R {
    row(
        path,
        title,
        RowKind::Choices {
            choices: list(items),
        },
    )
}
fn screen(title: &str, id: &str) -> R {
    row("", title, RowKind::Screen { screen: id.into() })
}
fn action(title: &str, id: &str) -> R {
    row("", title, RowKind::Action { action: id.into() })
}
fn info(title: &str, id: &str) -> R {
    row("", title, RowKind::Info { id: id.into() })
}

const HEIGHTS: &[(&str, &str)] = &[
    ("0", "Best"),
    ("2160", "=2160p (4K)"),
    ("1440", "=1440p"),
    ("1080", "=1080p"),
    ("720", "=720p"),
    ("480", "=480p"),
    ("360", "=360p"),
];
const PLAY_HEIGHTS: &[(&str, &str)] = &[
    ("0", "Automatic"),
    ("2160", "=2160p (4K)"),
    ("1440", "=1440p"),
    ("1080", "=1080p"),
    ("720", "=720p"),
    ("480", "=480p"),
    ("360", "=360p"),
];

/// The whole Settings screen for one system.
///
/// Four named blocks, the common things first; what only a few people change is behind "More
/// settings" of its group. Titles are the desktop's, the order is a phone's.
pub fn schema(os: Os) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    // Set by `block` and used up by the next section.
    let next: std::cell::Cell<Option<&str>> = std::cell::Cell::new(None);
    let block = |title: &'static str| next.set(Some(title));
    let mut section =
        |id: &str, title: &str, icon: &str, hint: &str, groups: Vec<(&str, Vec<R>)>| {
            let block = next.take();
            out.push(Section {
                id: id.into(),
                title: title.into(),
                icon: icon.into(),
                hint: hint.into(),
                starts_block: block.is_some(),
                block: block.filter(|t| !t.is_empty()).map(Into::into),
                groups: groups
                    .into_iter()
                    .map(|(t, rows)| Group {
                        title: (!t.is_empty()).then(|| t.into()),
                        rows: rows
                            .into_iter()
                            .filter(|r| r.1 == Os::Any || r.1 == os)
                            .map(|r| r.0)
                            .collect(),
                    })
                    .filter(|g: &Group| !g.rows.is_empty())
                    .collect(),
            });
        };

    block("");
    section(
        "appearance",
        "Appearance",
        "sun",
        "Theme, colour, glass, text size",
        vec![
            (
                "",
                vec![
                    segments(
                        "appearance.theme",
                        "Theme",
                        &[
                            ("\"system\"", "System"),
                            ("\"light\"", "Light"),
                            ("\"dark\"", "Dark"),
                        ],
                    ),
                    row("appearance.accent", "Accent colour", RowKind::Accent),
                ],
            ),
            (
                "Materials & motion",
                vec![
                    row(
                        "appearance.reduceTransparency",
                        "Liquid glass",
                        RowKind::Switch { inverted: true },
                    )
                    .hint(if os == Os::Ios {
                        "Bars, buttons and panels of glass that bends the light"
                    } else {
                        "Frosted, translucent bars and panels"
                    })
                    .when("appearance.lightweight", &["false"]),
                    segments(
                        "appearance.motion",
                        "Motion",
                        &[
                            ("\"system\"", "System"),
                            ("\"full\"", "Full"),
                            ("\"reduced\"", "Reduced"),
                        ],
                    )
                    .when("appearance.lightweight", &["false"]),
                    switch("appearance.lightweight", "Lightweight mode")
                        .hint("For older phones: no glass, shadows or animations"),
                ],
            ),
            (
                "Text & lists",
                vec![
                    choices(
                        "appearance.uiScale",
                        "Text size",
                        &[
                            ("80", "=80 %"),
                            ("90", "=90 %"),
                            ("100", "=100 %"),
                            ("110", "=110 %"),
                            ("125", "=125 %"),
                            ("140", "=140 %"),
                        ],
                    )
                    .hint("On top of the system's text size"),
                    segments(
                        "appearance.density",
                        "Row density",
                        &[
                            ("\"comfortable\"", "Comfortable"),
                            ("\"compact\"", "Compact"),
                        ],
                    ),
                    switch("appearance.showCategories", "Show categories"),
                ],
            ),
        ],
    );

    section("general", "General", "settings", "Language, start, copied links, deleting", vec![
        ("", vec![
            choices("general.language", "Language", &[
                ("\"\"", "Same as the system"),
                ("\"en\"", "=English"),
                ("\"cs\"", "=Čeština"),
                ("\"es\"", "=Español"),
                ("\"id\"", "=Bahasa Indonesia"),
                ("\"zh\"", "=简体中文"),
            ]),
        ]),
        ("Startup", vec![
            switch("downloads.continueOnStart", "Continue downloads when Prism starts")
                .hint("What was downloading or waiting in a queue when Prism closed starts again"),
            segments("appearance.startView", "Open on", &[
                ("\"all\"", "All downloads"),
                ("\"unfinished\"", "Unfinished"),
            ]),
        ]),
        ("Clipboard", vec![
            switch("clipboard.monitor", "Offer copied links")
                .hint("When you open Prism with a link in the clipboard, a small card offers to download it"),
            switch("clipboard.ask", "Ask before adding copied links")
                .hint("Off = copied links go straight into the list")
                .when("clipboard.monitor", &["true"]).on(Os::Android),
        ]),
        ("Deleting", vec![
            switch("general.confirmDelete", "Confirm before deleting"),
            switch("general.useTrash", "Use the trash")
                .hint("Deleted downloads can be restored until you empty the trash"),
            switch("general.removeDeletedFiles", "Remove downloads whose files were deleted")
                .hint("Finished downloads leave the list once their file is gone from the device").more(),
            switch("general.removeFinishedAtOnce", "Remove finished downloads from the list right away")
                .hint("Their files stay, and so do downloads kept with Keep in list").more(),
            choices("general.removeFinishedAfterDays", "Remove finished downloads from the list", &[
                ("0", "Never"), ("1", "After a day"), ("7", "After a week"), ("30", "After a month"),
            ]).hint("Their files stay, and so do downloads kept with Keep in list")
                .when("general.removeFinishedAtOnce", &["false"]).more(),
        ]),
    ]);

    section(
        "sounds",
        "Notifications & sounds",
        "bell",
        "What Prism tells you about",
        vec![
            (
                "Notifications",
                vec![
                    switch("general.notifications", "System notifications")
                        .hint("When downloads finish or fail while Prism is in the background"),
                    switch("mobile.notify.progress", "Download progress")
                        .on(Os::Android)
                        .hint("Off = the notification only says that Prism is downloading")
                        .when("general.notifications", &["true"]),
                    switch("mobile.notify.completed", "Download complete")
                        .when("general.notifications", &["true"]),
                    switch("mobile.notify.failed", "Download failed")
                        .when("general.notifications", &["true"]),
                    switch("mobile.notify.send", "Prism Send")
                        .when("general.notifications", &["true"]),
                    switch("mobile.notify.hideNames", "Hide names on the lock screen")
                        .when("general.notifications", &["true"]),
                    switch("mobile.notify.waiting", "Waiting or paused by the system")
                        .when("general.notifications", &["true"])
                        .more(),
                    switch("mobile.notify.queue", "Queue finished")
                        .when("general.notifications", &["true"])
                        .more(),
                ],
            ),
            (
                "Sounds & haptics",
                vec![
                    switch("mobile.haptics", "Haptic feedback")
                        .hint("A light tap when a download is added or finishes"),
                    switch("sounds.enabled", "Play sounds"),
                    row(
                        "sounds.volume",
                        "Volume",
                        RowKind::Slider {
                            min: 0.0,
                            max: 1.0,
                            step: 0.05,
                        },
                    )
                    .hint("Inside Prism; the system sets how loud notifications are")
                    .when("sounds.enabled", &["true"]),
                    switch("sounds.onComplete", "Download complete")
                        .when("sounds.enabled", &["true"]),
                    row(
                        "sounds.completeSound",
                        "Download complete sound",
                        RowKind::Sound {
                            kind: "complete".into(),
                        },
                    )
                    .hint("Plays when you pick one. A file of your own plays up to 5 seconds")
                    .when("sounds.enabled", &["true"]),
                    switch("sounds.onFailed", "Download failed").when("sounds.enabled", &["true"]),
                    switch("sounds.onQueueDone", "Queue finished")
                        .when("sounds.enabled", &["true"]),
                    switch("sounds.onAdded", "Download added").when("sounds.enabled", &["true"]),
                    row(
                        "sounds.customFailed",
                        "Download failed sound",
                        RowKind::Sound {
                            kind: "failed".into(),
                        },
                    )
                    .when("sounds.enabled", &["true"])
                    .more(),
                    row(
                        "sounds.customQueue",
                        "Queue finished sound",
                        RowKind::Sound {
                            kind: "queue".into(),
                        },
                    )
                    .when("sounds.enabled", &["true"])
                    .more(),
                    row(
                        "sounds.customAdded",
                        "Download added sound",
                        RowKind::Sound {
                            kind: "added".into(),
                        },
                    )
                    .when("sounds.enabled", &["true"])
                    .more(),
                ],
            ),
        ],
    );

    block("Downloads & network");
    section("downloads", "Downloads", "download", "Folder, questions, how many at once", vec![
        ("Where files go", vec![
            row("downloads.defaultDir", "Default folder", RowKind::Folder),
            switch("downloads.useCategoryFolders", "Sort into category folders")
                .hint("Videos go to the Video folder, music to Music…"),
            screen("Categories", "categories"),
            choices("mobile.saveToGallery", if os == Os::Ios { "Save to Photos" } else { "Show in Gallery" }, &[
                ("\"off\"", "Off"), ("\"images\"", "Images"), ("\"media\"", "Images and videos"),
            ]).hint(if os == Os::Ios { "A copy of finished files goes into Photos" } else { "Finished files show up in the Gallery app" }),
            choices("downloads.conflict", "When the file already exists", &[
                ("\"ask\"", "Ask me"), ("\"rename\"", "Rename the new file"), ("\"overwrite\"", "Overwrite"),
            ]),
        ]),
        ("New downloads", vec![
            switch("general.showCaptureDialog", "Ask before downloading")
                .hint("Off = what you share or tap starts right away with your settings"),
            switch("general.skipDialogForCategorized", "Skip it for files with a category")
                .hint("Videos, music, documents… start right away in their category's folder; other files still ask")
                .when("general.showCaptureDialog", &["true"]),
            switch("downloads.autoStart", "Start downloads automatically")
                .hint("Off = shared links wait in the list until you start them"),
        ]),
        ("Performance", vec![
            number("downloads.maxSimultaneous", "Downloads at once", 0, 20, 1, "")
                .hint("0 = no limit. The others wait and start as downloads finish, queues included"),
            number("downloads.defaultConnections", "Connections per download", 1, 32, 1, "")
                .hint("More connections are faster, but use more battery"),
            // The core takes no more than 32.
            number("downloads.maxConnections", "Maximum connections", 1, 32, 1, "").more(),
            number("downloads.maxRetries", "Retries before failing", 0, 100, 1, "")
                .hint("Waiting for a connection doesn't count").more(),
            switch("downloads.verifyChecksums", "Verify checksums when known").more(),
            switch("downloads.useServerTimestamp", "Use server timestamp")
                .hint("Set downloaded file dates from the server when available").more(),
        ]),
        ("When a download finishes", vec![
            switch("general.showCompletionDialog", "Show finished downloads")
                .hint("A small card with Open while Prism is open"),
            switch("downloads.openWhenFinished", "Open finished files")
                .hint("While Prism is open, files of these types open by themselves"),
            tags("downloads.openTypes", "File types to open", "pdf")
                .hint("Programs and scripts never open by themselves.")
                .when("downloads.openWhenFinished", &["true"]),
        ]),
        ("Archives", vec![
            switch("archives.autoExtract", "Extract archives when they finish")
                .hint("ZIP, 7z, RAR and tar files go into a new folder named after the archive, next to it."),
            switch("archives.deleteAfter", "Delete the archive after extracting")
                .hint("Only when every file came out. The archive is deleted permanently.")
                .when("archives.autoExtract", &["true"]),
            row("archives.passwords", "Archive passwords", RowKind::Tags { placeholder: None, secret: true })
                .hint("Tried in this order for encrypted archives.").more(),
        ]),
    ]);

    section("video", "Video & streams", "video", "Quality, audio, subtitles, playlists", vec![
        ("Defaults", vec![
            choices("video.preferredHeight", "Preferred quality", HEIGHTS),
            segments("video.container", "Container", &[
                ("\"mp4\"", "=MP4"), ("\"mkv\"", "=MKV"), ("\"webm\"", "=WebM"),
            ]).hint(if os == Os::Ios { "Photos and the system player open only MP4" } else { "MP4 plays everywhere" }),
            segments("video.audioFormat", "Audio format", &[
                ("\"m4a\"", "=M4A"), ("\"mp3\"", "=MP3"), ("\"opus\"", "=OPUS"), ("\"flac\"", "=FLAC"),
            ]),
            switch("video.remuxToMp4", "Save TS and MKV videos as MP4")
                .hint("The picture and the sound are only copied, so the quality stays the same"),
            switch("video.removeAfterRemux", "Then delete the original file")
                .hint("For good, once the MP4 is checked").when("video.remuxToMp4", &["true"]),
            choices("video.preferredCodec", "Preferred codec", &[
                ("\"\"", "Automatic"), ("\"h264\"", "=H.264"), ("\"vp9\"", "=VP9"), ("\"av1\"", "=AV1"),
            ]).hint("Used when a video comes in several codecs at the same quality").more(),
            switch("video.accelerate", "Accelerate with Prism’s engine")
                .hint("Multi-connection download of direct formats, then merge with ffmpeg").more(),
            text("video.fileTemplate", "File name template", "%(title)s [%(id)s].%(ext)s").more(),
        ]),
        ("Subtitles", vec![
            switch("video.embedSubtitles", "Embed subtitles"),
            switch("video.writeSubtitles", "Save subtitles as files").hint("Next to the video, as .srt or .vtt"),
            segments("video.subtitleFormat", "Subtitle files", &[("\"srt\"", "=SRT"), ("\"original\"", "Original")])
                .hint("SRT plays in almost every player").when("video.writeSubtitles", &["true"]),
            text("video.subtitleLangs", "Subtitle languages", "cs, en.*").hint("e.g. en.*, cs, all"),
            switch("video.autoSubtitles", "Auto-generated subtitles").hint("When a video has none in these languages"),
        ]),
        ("Playlists", vec![
            switch("video.playlistFolder", "Put playlists in their own folder")
                .hint("Named after the playlist, inside the download folder"),
            switch("video.numberPlaylistVideos", "Number playlist videos")
                .hint("Starts each file name with the video's position in the playlist: 01 - Title"),
        ]),
        ("In the file", vec![
            choices("video.sponsorblock", "SponsorBlock", &[
                ("\"off\"", "Off"), ("\"mark\"", "Mark chapters"), ("\"remove\"", "Remove"),
            ]),
            switch("video.embedThumbnail", "Embed thumbnail").more(),
            switch("video.embedMetadata", "Embed metadata").more(),
            switch("video.embedChapters", "Embed chapters").more(),
        ]),
    ]);

    section("torrents", "Torrents", "torrent", "Seeding, folder, port", vec![
        ("Where files go", vec![
            row("connection.torrentFolder", "Folder for torrents", RowKind::Folder)
                .hint("Not set = by category, like other downloads"),
            inverted("connection.torrentNoFolder", "A folder for each torrent")
                .hint("Off = the files go straight into the save folder, unless something there has the same name"),
        ]),
        ("Seeding", vec![
            switch("torrents.seed", "Seed when finished")
                .hint("Others can download the finished files from you"),
            row("torrents.seedRatio", "Up to ratio", RowKind::Choices { choices: list(&[
                ("0.5", "=0.5"), ("1.0", "=1.0"), ("2.0", "=2.0"), ("3.0", "=3.0"), ("0.0", "No limit"),
            ]) }).when("torrents.seed", &["true"]),
            choices("torrents.seedMinutes", "At most", &[
                ("60", "1 hour"), ("360", "6 hours"), ("1440", "24 hours"), ("10080", "7 days"), ("0", "No limit"),
            ]).when("torrents.seed", &["true"]),
            switch("mobile.seedOnPower", "Seed only on Wi-Fi and a charger").when("torrents.seed", &["true"]),
            row("torrents.uploadLimit", "Upload limit", RowKind::Rate).hint("0 = no limit"),
            number("connection.torrentPort", "Port for other peers", 0, 65535, 1, "")
                .hint("0 = automatic. Set the port your router or VPN forwards; Prism uses it after a restart").more(),
            tags("connection.torrentTrackers", "Extra trackers", "udp://tracker.example.org:1337/announce")
                .hint("Added to every torrent next to its own; private torrents keep only theirs").more(),
        ]),
    ]);

    section(
        "speed",
        "Speed & queues",
        "speed-limiter",
        "Limit, queues, scheduler",
        vec![
            (
                "Global speed limiter",
                vec![
                    switch(
                        "downloads.speedLimiterEnabled",
                        "Limit total download speed",
                    ),
                    row("downloads.speedLimit", "Limit", RowKind::Rate),
                    switch("downloads.limiterOffOnStart", "Start with the limiter off")
                        .hint("Even if it was on when Prism closed"),
                    row("downloads.speedPresets", "Quick limits", RowKind::Rates)
                        .hint(if os == Os::Ios {
                            "In the Limit menu above the list"
                        } else {
                            "Offered when you tap Speed limit on a download"
                        })
                        .more(),
                ],
            ),
            (
                "One after another",
                vec![
                    screen("Queues", "queues").hint("Downloads that wait for their turn"),
                    screen("Scheduler", "scheduler")
                        .hint("When a queue starts and stops by itself"),
                ],
            ),
        ],
    );

    section("mobile", "Mobile data & battery", "wifi", "When Prism may download", vec![
        ("Mobile data", vec![
            choices("mobile.network.policy", "Download on mobile data", &[
                ("\"always\"", "Always"), ("\"ask\"", "Ask for big files"), ("\"wifiOnly\"", "Only on Wi-Fi"),
            ]),
            number("mobile.network.askAboveMb", "Ask above", 10, 5000, 10, "MB")
                .hint("A file whose size isn't known counts as big")
                .when("mobile.network.policy", &["\"ask\""]),
            switch("mobile.network.torrentsWifiOnly", "Torrents only on Wi-Fi")
                .hint("Torrents upload too, so they use a lot of data"),
            switch("mobile.network.roaming", "Download while roaming").on(Os::Android),
        ]),
        ("Battery", vec![
            choices("mobile.battery.pauseBelow", "Pause on low battery", &[
                ("0", "Off"), ("10", "=10 %"), ("15", "=15 %"), ("20", "=20 %"), ("30", "=30 %"),
            ]).hint("Downloads go on once the charger is connected"),
            switch("mobile.battery.chargingOnly", "Only while charging"),
            segments("mobile.battery.saver", "In battery saver", &[
                ("\"continue\"", "Continue"), ("\"pause\"", "Pause"),
            ]),
            switch("mobile.battery.keepScreenOn", "Keep the screen on")
                .hint("While something downloads and Prism is open"),
        ]),
        ("In the background", vec![
            action("Unrestricted battery use", "batteryExemption")
                .hint("Some phones otherwise stop downloads when Prism isn't open").on(Os::Android),
            choices("mobile.background.mode", "Background downloads", &[
                ("\"auto\"", "Automatic"), ("\"system\"", "Always through the system"), ("\"appOnly\"", "Only while Prism is open"),
            ]).hint("Automatic: when you leave Prism, the system finishes plain files. Torrents and video processing run only for a while.").on(Os::Ios),
            // The app fills in {device}: "iPhone" or "iPad".
            switch("mobile.background.keepAwake", "Keep going with the screen off")
                .hint("Prism plays silence while it downloads, so {device} doesn't put it to sleep. It uses more battery. Music from other apps keeps playing.")
                .when("mobile.background.mode", &["\"auto\"", "\"system\""]).on(Os::Ios),
            switch("mobile.background.liveActivity", "Progress on the lock screen").on(Os::Ios),
        ]),
    ]);

    section("connection", "Connection & proxy", "globe", "Usually fine as it is", vec![
        ("", vec![
            segments("proxy.mode", "Proxy", &[
                ("\"none\"", "None"), ("\"system\"", "System"), ("\"http\"", "=HTTP(S)"), ("\"socks5\"", "=SOCKS5"),
            ]),
            text("proxy.address", "Address", "host:port").when("proxy.mode", &["\"http\"", "\"socks5\""]),
            text("proxy.username", "User name", "").when("proxy.mode", &["\"http\"", "\"socks5\""]),
            secret("proxy.password", "Password").when("proxy.mode", &["\"http\"", "\"socks5\""]),
            tags("proxy.bypass", "Bypass for", "*.example.com").hint("Hosts that connect directly")
                .when("proxy.mode", &["\"http\"", "\"socks5\""]),
            tags("proxy.onlyFor", "Only for these sites", "youtube.com")
                .hint("An address covers its subdomains too. With nothing listed, all sites use the proxy")
                .when("proxy.mode", &["\"http\"", "\"socks5\""]),
            switch("proxy.torrents", "Use it for torrents too")
                .hint("Connections to peers go through it. Takes effect after a restart.")
                .when("proxy.mode", &["\"socks5\""]),
        ]),
        ("Connection", vec![
            segments("connection.httpVersion", "HTTP version", &[
                ("\"http1\"", "=HTTP/1.1"), ("\"auto\"", "Automatic (HTTP/2)"),
            ]).hint("HTTP/1.1 opens one TCP connection per segment — fastest for bulk transfers"),
            number("connection.maxConnectionsPerHost", "Connections per server", 0, 64, 1, "")
                .hint("0 = no limit; Prism also learns limits servers enforce"),
            number("connection.connectTimeoutSecs", "Connect timeout", 3, 120, 1, "s").more(),
            number("connection.readTimeoutSecs", "Read timeout", 5, 300, 5, "s").more(),
            text("connection.userAgent", "User agent", "").hint("Empty = a current Chrome user agent").more(),
        ]),
    ]);

    block("Parts of Prism");
    section("prismBrowser", "Prism Browser", "browser", "Search, tabs, downloads from pages", vec![
        ("Search", vec![
            choices("mobile.browser.searchEngine", "Search engine", &[
                ("\"google\"", "=Google"), ("\"seznam\"", "=Seznam"), ("\"duckduckgo\"", "=DuckDuckGo"),
                ("\"bing\"", "=Bing"), ("\"custom\"", "Other…"),
            ]),
            text("mobile.browser.customSearch", "Search address", "https://example.com/?q=%s")
                .hint("%s is replaced by what you type")
                .when("mobile.browser.searchEngine", &["\"custom\""]),
            switch("mobile.browser.suggestions", "Search suggestions")
                .hint("Sends what you type to the search engine; never from a private tab"),
        ]),
        ("Tabs", vec![
            text("mobile.browser.home", "Home page", "").hint("Empty = Prism Browser's own start page"),
            switch("mobile.browser.restoreTabs", "Restore tabs").hint("Private tabs never come back"),
            switch("mobile.browser.closePrivate", "Close private tabs when you leave Prism"),
        ]),
        ("Pages", vec![
            switch("mobile.browser.blockAds", "Block ads and trackers"),
            switch("mobile.browser.blockPopups", "Block pop-ups"),
            switch("mobile.browser.desktopSite", "Always desktop site"),
        ]),
        ("Downloads from pages", vec![
            switch("mobile.browser.captureDownloads", "Prism offers files from pages")
                .hint("Tapping a link to a file of these types offers it for download in Prism"),
            switch("capture.videoButton", "Show “Download video” on web pages"),
            segments("capture.videoButtonStyle", "Button on videos", &[
                ("\"full\"", "With text"), ("\"compact\"", "Just the icon"),
            ]).when("capture.videoButton", &["true"]),
            number("capture.videoMinDurationSecs", "Only for videos longer than", 0, 3600, 5, "s")
                .when("capture.videoButton", &["true"]).more(),
            tags("capture.extensions", "File extensions", "zip").more(),
            tags("capture.mimeTypes", "MIME types", "application/zip").more(),
            number("capture.minSizeKb", "Ignore files smaller than", 0, 1_000_000, 100, "KB").more(),
            tags("capture.excludedSites", "Never capture from", "*.example.com").hint("Wildcards allowed").more(),
            choices("capture.browserSession", "Browser sign-in", &[
                ("\"all\"", "From every site"), ("\"sites\"", "Only from the sites below"), ("\"off\"", "From no site"),
            ]).hint("The cookies and sign-in headers the browser sends with a download, for files that need you signed in").more(),
            tags("capture.sessionSites", "Sites that may sign in", "example.com")
                .hint("The page or the file's address; wildcards allowed")
                .when("capture.browserSession", &["\"sites\""]).more(),
        ]),
        ("Privacy", vec![
            switch("mobile.browser.history", "Save history"),
            action("Clear browsing data", "clearBrowsing"),
        ]),
    ]);

    section("prismTube", "Prism Tube & player", "play", "Quality, captions, gestures, subscriptions", vec![
        ("Playback", vec![
            choices("mobile.tube.qualityWifi", "Quality on Wi-Fi", PLAY_HEIGHTS),
            choices("mobile.tube.qualityMobile", "Quality on mobile data", PLAY_HEIGHTS),
            switch("mobile.tube.background", "Play in the background"),
            switch("mobile.tube.pip", "Picture in picture").hint("When you leave Prism while a video plays"),
            switch("mobile.tube.autoplay", "Autoplay next").hint("Playlists always play on"),
            switch("mobile.tube.skipSponsors", "Skip sponsored parts")
                .hint("Asks the SponsorBlock service about the video without saying which one it is"),
        ]),
        ("Player", vec![
            choices("mobile.player.skipSecs", "Double tap skips", &[
                ("5", "=5 s"), ("10", "=10 s"), ("15", "=15 s"), ("30", "=30 s"),
            ]),
            choices("mobile.player.holdSpeed", "Hold to speed up", &[
                ("0.0", "Off"), ("1.5", "=1.5×"), ("2.0", "=2×"), ("3.0", "=3×"),
            ]),
            switch("mobile.player.swipe", "Swipe for brightness and volume").hint(
                if os == Os::Ios { "The left side changes brightness" } else { "Brightness on the left, volume on the right" },
            ),
            switch("mobile.player.remember", "Remember position"),
            switch("mobile.player.background", "Play downloaded files in the background"),
        ]),
        ("Captions", vec![
            switch("mobile.tube.captions", "Captions"),
            text("mobile.tube.captionsLanguage", "Caption language", "cs").hint("Empty = the app's language")
                .when("mobile.tube.captions", &["true"]),
            switch("mobile.tube.autoCaptions", "Auto-generated subtitles").when("mobile.tube.captions", &["true"]),
        ]),
        ("Your subscriptions", vec![
            action("Import from YouTube", "importTube")
                .hint("A file from Google Takeout, NewPipe, FreeTube or Prism"),
            action("Export", "exportTube"),
        ]),
        ("Content", vec![
            text("mobile.tube.region", "Content region", "CZ").hint("Empty = same as the system"),
            text("mobile.tube.language", "Content language", "cs").hint("Empty = the app's language"),
        ]),
        ("Privacy", vec![
            switch("mobile.tube.history", "Save watch history").hint("Only on this device"),
            switch("mobile.tube.searchHistory", "Save search history").hint("Only on this device"),
            action("Clear watch history", "clearWatchHistory"),
            action("Clear search history", "clearSearchHistory"),
        ]),
    ]);

    section(
        "send",
        "Prism Send",
        "send",
        "Name of this device, folder, PIN",
        vec![(
            "",
            vec![
                text("send.alias", "Device name", ""),
                row("send.folder", "Received files go to", RowKind::Folder)
                    .hint("Not set = the Prism Send folder in the download folder"),
                switch("send.addToList", "Show received files in the download list"),
                secret("send.pin", "Ask senders for a PIN")
                    .hint("Empty = no PIN. You confirm every file either way"),
                switch("send.fast", "Several connections between Prisms").more(),
            ],
        )],
    );

    block("Data & help");
    section(
        "storage",
        "Storage",
        "hard-drive",
        "What takes space and what can be cleared",
        vec![("", vec![screen("Storage", "storage")])],
    );
    section(
        "statistics",
        "Statistics",
        "stats",
        "How much Prism has downloaded",
        vec![("", vec![screen("Statistics", "statistics")])],
    );
    section(
        "backup",
        "Backup & transfer",
        "export",
        "The list and the settings in a file",
        vec![
            (
                "Download list",
                vec![
                    action("Export the download list", "exportList")
                        .hint("All downloads with their state, as JSON"),
                    action("Import a download list", "importList"),
                ],
            ),
            (
                "Settings",
                vec![
                    action("Export settings", "exportSettings")
                        .hint("The file contains your saved passwords. Keep it safe."),
                    action("Import settings", "importSettings"),
                ],
            ),
        ],
    );
    section("advanced", "Advanced", "options", "AI models, site grabber, detailed log", vec![
        ("AI models", vec![
            screen("Download a model", "models")
                .hint("Find a model by its name, a link or a search. Prism picks the files worth downloading and puts them in the Hugging Face queue."),
            text("huggingFace.endpoint", "Server", "https://huggingface.co").more(),
            secret("huggingFace.token", "Access token"),
            row("huggingFace.folder", "Models folder", RowKind::Folder).more(),
        ]),
        ("Site grabber defaults", vec![
            number("grabber.defaultDepth", "Link depth", 0, 10, 1, ""),
            number("grabber.maxPages", "Maximum pages", 10, 20000, 10, ""),
            number("grabber.concurrentRequests", "Parallel requests", 1, 32, 1, "").more(),
            switch("grabber.respectRobots", "Respect robots.txt").more(),
        ]),
        ("Troubleshooting", vec![
            switch("mobile.verboseLog", "Detailed log"),
        ]),
    ]);
    section("about", "About Prism", "info", "Version, news, diagnostics, licences", vec![
        ("", vec![
            info("Version", "version"),
            screen("Diagnostics", "diagnostics").hint("Version, errors and a log you can share. Nothing leaves the device by itself."),
            action("Run the welcome guide again", "welcome"),
        ]),
        ("Prism", vec![
            switch("announcements.enabled", "Show announcements")
                .hint("Now and then, news from Prism's authors, like a new community or a survey. Prism downloads one small file from GitHub for them and sends nothing about you."),
            row("", "Star it on GitHub", RowKind::Link { url: "https://github.com/FortoGraphy/prism-download-manager".into() }),
            row("", "Join Discord", RowKind::Link { url: "https://discord.gg/ftQqvC27PB".into() }),
        ]),
        ("Built from", vec![
            info("yt-dlp", "ytdlp").hint("Part of the app: it gets newer with each version of Prism"),
            info("ffmpeg", "ffmpeg"),
            screen("Licences", "licences"),
        ]),
    ]);

    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::{Mobile, at, full_json};
    use serde_json::Value;
    use std::collections::BTreeSet;

    /// The languages somebody can choose, without English: its texts are the keys themselves.
    fn languages() -> Vec<String> {
        let rows = |os| schema(os).into_iter().flat_map(|s| s.groups);
        let row = rows(Os::Android)
            .flat_map(|g| g.rows)
            .find(|r| r.path == "general.language");
        let RowKind::Choices { choices } = row.unwrap().kind else {
            panic!("the language isn't a list");
        };
        let codes = choices
            .iter()
            .map(|c| serde_json::from_str::<String>(&c.value).unwrap());
        codes
            .filter(|c| !["", "en"].contains(&c.as_str()))
            .collect()
    }

    fn read(file: &str) -> Value {
        let file = format!("{}/../../{file}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read(&file).unwrap_or_else(|e| panic!("{file}: {e}"));
        serde_json::from_slice(&text).unwrap_or_else(|e| panic!("{file}: {e}"))
    }

    /// Every language with the texts the apps have for it: those of the PC and of the phones.
    pub(crate) fn catalogs() -> Vec<(String, Value)> {
        let whole = |l: String| {
            let mut texts = read(&format!("app/src/locales/{l}.json"));
            crate::settings::merge(&mut texts, &read(&format!("mobile/i18n/{l}.json")));
            (l, texts)
        };
        languages().into_iter().map(whole).collect()
    }

    /// What `keys` lack in each language.
    fn untranslated(keys: &BTreeSet<String>) -> Vec<String> {
        let mut missing = Vec::new();
        for (l, texts) in catalogs() {
            let without = keys.iter().filter(|k| texts.get(k.as_str()).is_none());
            missing.extend(without.map(|k| format!("{l}: {k}")));
        }
        missing
    }

    /// A language somebody can choose has a file for every part of the apps, with the same texts
    /// and the same `{names}` in them as the Czech one.
    #[test]
    fn no_language_has_a_hole() {
        let name = regex::Regex::new(r"\{\w+\}").unwrap();
        let names = |t: &str| -> BTreeSet<String> {
            name.find_iter(t).map(|m| m.as_str().to_string()).collect()
        };
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let mut parts = vec!["mobile/i18n/".to_string()];
        for folder in ["mobile/i18n/app", "mobile/i18n/ios"] {
            for e in std::fs::read_dir(format!("{root}/{folder}")).unwrap() {
                let file = e.unwrap().file_name().into_string().unwrap();
                if let Some(part) = file.strip_suffix("cs.json") {
                    parts.push(format!("{folder}/{part}"));
                }
            }
        }
        assert!(parts.len() > 2, "{parts:?}");
        let mut wrong = Vec::new();
        for part in parts {
            let cs = read(&format!("{part}cs.json"));
            let cs = cs.as_object().unwrap();
            for l in languages().iter().filter(|l| *l != "cs") {
                let file = format!("{part}{l}.json");
                if !std::path::Path::new(&format!("{root}/{file}")).exists() {
                    wrong.push(format!("{file} is missing"));
                    continue;
                }
                let texts = read(&file);
                for key in cs.keys() {
                    // A text with a number has "other" at least: what every form falls back to.
                    let text = match texts.get(key) {
                        Some(Value::Object(forms)) => forms.get("other"),
                        one => one,
                    };
                    match text.and_then(Value::as_str) {
                        None => wrong.push(format!("{file}: {key}")),
                        Some("") => {}
                        Some(t) if names(t) != names(key) => {
                            wrong.push(format!("{file}: other names in: {key}"));
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Every row writes to a setting that exists and offers only values it takes.
    #[test]
    fn rows_match_the_settings() {
        for os in [Os::Android, Os::Ios] {
            let core = prism_core::settings::Settings::default();
            let json = full_json(&core, &Mobile::default());
            for s in schema(os) {
                for r in s.groups.iter().flat_map(|g| &g.rows) {
                    if let Some(c) = &r.show_if {
                        assert!(at(&json, &c.path).is_some(), "{}: {}", r.title, c.path);
                    }
                    if r.path.is_empty() {
                        continue;
                    }
                    assert!(at(&json, &r.path).is_some(), "no setting {}", r.path);
                    if let RowKind::Choices { choices } | RowKind::Segments { choices } = &r.kind {
                        for c in choices {
                            let v: Value = serde_json::from_str(&c.value).unwrap();
                            let patch = crate::settings::nested(&r.path, v.clone());
                            let mut core = core.clone();
                            let taken = match patch.get("mobile") {
                                Some(m) => {
                                    let mut j = serde_json::to_value(Mobile::default()).unwrap();
                                    crate::settings::merge(&mut j, m);
                                    serde_json::from_value::<Mobile>(j)
                                        .map(|m| full_json(&core, &m))
                                }
                                None => core
                                    .apply_patch(&patch)
                                    .map(|()| full_json(&core, &Mobile::default())),
                            };
                            let after =
                                taken.unwrap_or_else(|e| panic!("{} = {}: {e}", r.path, c.value));
                            assert_eq!(at(&after, &r.path), Some(&v), "{}", r.path);
                        }
                    }
                }
            }
        }
    }

    fn without_tests(source: &str) -> &str {
        let tests = ["mod tests", "pub(crate) mod tests"].map(|m| format!("#[cfg(test)]\n{m} {{"));
        let end = tests.iter().find_map(|t| source.find(t.as_str()));
        end.map_or(source, |at| &source[..at])
    }

    /// Nor any sentence of the door. They are read from its own source, so a new one can't be
    /// forgotten.
    #[test]
    fn every_sentence_is_translated() {
        let found = regex::Regex::new(
            r#"(?s)\b(?:fail|Text::new|t|wrong_file)\(\s*(?:e, )?"((?:[^"\\]|\\.)*)"|=> (?:\{|\()?\s*"([A-Z][^"]*)"|WRONG: &str = "([^"]*)""#,
        )
        .unwrap();
        let mut keys = BTreeSet::new();
        for source in [
            include_str!("lib.rs"),
            include_str!("share.rs"),
            include_str!("downloads.rs"),
            include_str!("video.rs"),
            include_str!("lists.rs"),
            include_str!("files.rs"),
            include_str!("handoff.rs"),
            include_str!("texts.rs"),
        ] {
            let code = without_tests(source);
            let mut any = false;
            for c in found.captures_iter(code) {
                let key = c.iter().skip(1).flatten().next().unwrap().as_str();
                any = true;
                keys.insert(key.to_string());
            }
            assert!(any, "nothing found: the pattern is out of date");
        }
        // And whatever else looks like a sentence, in every part of the door.
        let sentence = regex::Regex::new(r#""([A-Z][^"\\]* [^"\\]*[.!?])""#).unwrap();
        for source in [
            include_str!("browser.rs"),
            include_str!("tube.rs"),
            include_str!("play.rs"),
            include_str!("hls.rs"),
            include_str!("send.rs"),
            include_str!("settings.rs"),
            include_str!("network.rs"),
            include_str!("lib.rs"),
            include_str!("lists.rs"),
            include_str!("sites.rs"),
            include_str!("texts.rs"),
            include_str!("../../prism-tube/src/library/import.rs"),
        ] {
            let code = without_tests(source);
            for line in code.lines().filter(|l| !l.trim_start().starts_with("//")) {
                keys.extend(sentence.captures_iter(line).map(|c| c[1].to_string()));
            }
        }
        // What a running download does shows with and without a percentage.
        let code = include_str!("texts.rs");
        let from = code.find("pub fn detail(").unwrap();
        let code = &code[from..from + code[from..].find("\n}\n").unwrap()];
        let doing = regex::Regex::new(r#"=> (?:\{\s*)?"([A-Z][^"]*)""#).unwrap();
        assert!(doing.captures_iter(code).count() > 10);
        keys.extend(
            doing
                .captures_iter(code)
                .map(|c| format!("{} {{percent}}", &c[1])),
        );
        let missing = untranslated(&keys);
        assert!(
            missing.is_empty(),
            "not translated:\n{}",
            missing.join("\n")
        );
    }

    /// Nothing on the Settings screen stays in English for the others.
    #[test]
    fn everything_is_translated() {
        let mut keys = BTreeSet::new();
        let mut need = |t: &str| {
            if !t.is_empty() {
                keys.insert(t.to_string());
            }
        };
        for os in [Os::Android, Os::Ios] {
            for s in schema(os) {
                need(&s.title);
                need(&s.hint);
                need(s.block.as_deref().unwrap_or(""));
                for g in &s.groups {
                    need(g.title.as_deref().unwrap_or(""));
                    for r in &g.rows {
                        need(&r.title);
                        need(r.hint.as_deref().unwrap_or(""));
                        if let RowKind::Choices { choices } | RowKind::Segments { choices } =
                            &r.kind
                        {
                            choices
                                .iter()
                                .filter(|c| !c.verbatim)
                                .for_each(|c| need(&c.title));
                        }
                    }
                }
            }
        }
        let missing = untranslated(&keys);
        assert!(
            missing.is_empty(),
            "not translated:\n{}",
            missing.join("\n")
        );
    }
}
