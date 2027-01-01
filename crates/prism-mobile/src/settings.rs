//! Settings only a phone needs, kept in `mobile.json` beside the database, and the typed view of
//! all settings the apps read.
//!
//! The core drops keys it doesn't know, so these live in their own file. The Settings screen
//! writes both through one call ([`crate::Prism::set_setting`]); paths starting with `mobile.`
//! come here.

use prism_core::settings as core;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum MobileData {
    Always,
    /// Files over [`NetworkSettings::ask_above_mb`] wait for a yes.
    #[default]
    Ask,
    WifiOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct NetworkSettings {
    pub policy: MobileData,
    pub ask_above_mb: u32,
    /// Roaming counts as mobile data; off = nothing downloads then.
    pub roaming: bool,
    pub torrents_wifi_only: bool,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            policy: MobileData::Ask,
            ask_above_mb: 100,
            roaming: false,
            torrents_wifi_only: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum SaverMode {
    /// Go on, without animations.
    #[default]
    Continue,
    Pause,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct BatterySettings {
    /// Percent; 0 = never.
    pub pause_below: u32,
    pub charging_only: bool,
    pub saver: SaverMode,
    pub keep_screen_on: bool,
}

impl Default for BatterySettings {
    fn default() -> Self {
        Self {
            pause_below: 15,
            charging_only: false,
            saver: SaverMode::Continue,
            keep_screen_on: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundMode {
    /// iOS: the core while the app is open, the system once it isn't.
    #[default]
    Auto,
    /// iOS: plain files always through the system.
    System,
    /// Only while the app is open.
    AppOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct BackgroundSettings {
    pub mode: BackgroundMode,
    pub live_activity: bool,
    /// iOS: play silence while something downloads, so the system doesn't put Prism to sleep.
    #[uniffi(default = false)]
    pub keep_awake: bool,
}

impl Default for BackgroundSettings {
    fn default() -> Self {
        Self {
            mode: BackgroundMode::Auto,
            live_activity: true,
            keep_awake: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct NotifySettings {
    pub progress: bool,
    pub completed: bool,
    pub failed: bool,
    pub waiting: bool,
    pub queue: bool,
    pub send: bool,
    pub hide_names: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            progress: true,
            completed: true,
            failed: true,
            waiting: true,
            queue: true,
            send: true,
            hide_names: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum GalleryMode {
    #[default]
    Off,
    Images,
    Media,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserSettings {
    /// "google", "seznam", "duckduckgo", "bing" or "custom" with [`Self::custom_search`].
    pub search_engine: String,
    /// An address with `%s` for the searched words.
    pub custom_search: String,
    pub suggestions: bool,
    /// "" = Prism Browser's own start page.
    pub home: String,
    pub restore_tabs: bool,
    pub history: bool,
    pub close_private: bool,
    pub desktop_site: bool,
    pub block_popups: bool,
    pub block_ads: bool,
    /// Links to files with these settings' types download instead of opening.
    pub capture_downloads: bool,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            search_engine: "google".into(),
            custom_search: String::new(),
            suggestions: true,
            home: String::new(),
            restore_tabs: true,
            history: true,
            close_private: false,
            desktop_site: false,
            block_popups: true,
            block_ads: false,
            capture_downloads: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct TubeSettings {
    /// Lines of picture; 0 = automatic.
    pub quality_wifi: u32,
    pub quality_mobile: u32,
    pub background: bool,
    pub pip: bool,
    pub captions: bool,
    /// "" = the app's language.
    pub captions_language: String,
    pub auto_captions: bool,
    pub autoplay: bool,
    /// Two-letter country; "" = the system's.
    pub region: String,
    /// "" = the app's language.
    pub language: String,
    pub history: bool,
    pub search_history: bool,
    /// Skip sponsored parts while playing (SponsorBlock).
    pub skip_sponsors: bool,
}

impl Default for TubeSettings {
    fn default() -> Self {
        Self {
            quality_wifi: 0,
            quality_mobile: 480,
            background: true,
            pip: true,
            captions: false,
            captions_language: String::new(),
            auto_captions: true,
            autoplay: false,
            region: String::new(),
            language: String::new(),
            history: true,
            search_history: true,
            skip_sponsors: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayerSettings {
    pub swipe: bool,
    pub skip_secs: u32,
    /// 0 = holding does nothing.
    pub hold_speed: f64,
    pub remember: bool,
    pub background: bool,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            swipe: true,
            skip_secs: 10,
            hold_speed: 2.0,
            remember: true,
            background: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct Mobile {
    pub network: NetworkSettings,
    pub battery: BatterySettings,
    pub background: BackgroundSettings,
    pub notify: NotifySettings,
    pub browser: BrowserSettings,
    pub tube: TubeSettings,
    pub player: PlayerSettings,
    pub haptics: bool,
    pub save_to_gallery: GalleryMode,
    /// Seeding waits for Wi-Fi and a charger.
    pub seed_on_power: bool,
    pub verbose_log: bool,
    /// Not used any more: the database says whether this is the first start ([`never_used`]).
    pub started_before: bool,
}

impl Default for Mobile {
    fn default() -> Self {
        Self {
            network: Default::default(),
            battery: Default::default(),
            background: Default::default(),
            notify: Default::default(),
            browser: Default::default(),
            tube: Default::default(),
            player: Default::default(),
            haptics: true,
            save_to_gallery: GalleryMode::Off,
            seed_on_power: true,
            verbose_log: false,
            started_before: false,
        }
    }
}

/// `mobile.json`: read once, written whole through a temporary file, so a killed app leaves the
/// old or the new settings, never half of them.
pub(crate) struct Store {
    path: PathBuf,
    state: parking_lot::Mutex<State>,
}

struct State {
    value: Mobile,
    /// The file is there but couldn't be read (a passing error, a locked phone): it is tried
    /// again, and never overwritten before.
    unread: bool,
}

impl State {
    fn read(&mut self, path: &Path) {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.unread = false;
                return;
            }
            Err(e) => {
                tracing::warn!("mobile.json can't be read now: {e}");
                self.unread = true;
                return;
            }
        };
        self.unread = false;
        let (value, whole) = match serde_json::from_slice::<Value>(&bytes) {
            Ok(saved) if saved.is_object() => fitting(&Mobile::default(), &saved),
            _ => (Mobile::default(), false),
        };
        self.value = value;
        if !whole {
            // For the diagnostics, and for a version that understands it.
            tracing::warn!("some settings in mobile.json can't be read; they have their defaults");
            if let Err(e) = keep_aside(path) {
                tracing::warn!("mobile.json isn't kept aside: {e}");
            }
        }
    }
}

impl Store {
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("mobile.json");
        let mut state = State {
            value: Mobile::default(),
            unread: false,
        };
        state.read(&path);
        Self {
            path,
            state: parking_lot::Mutex::new(state),
        }
    }

    fn state(&self) -> parking_lot::MutexGuard<'_, State> {
        let mut state = self.state.lock();
        if state.unread {
            state.read(&self.path);
        }
        state
    }

    pub fn get(&self) -> Mobile {
        self.state().value.clone()
    }

    /// Merges a JSON patch. A value of the wrong type is refused and nothing changes.
    pub fn patch(&self, patch: &Value) -> anyhow::Result<Mobile> {
        let mut state = self.state();
        let mut json = serde_json::to_value(&state.value)?;
        merge(&mut json, patch);
        self.write(&mut state, serde_json::from_value(json)?)
    }

    /// Takes the values of a file from elsewhere that can be used here.
    pub fn import(&self, saved: &Value) -> anyhow::Result<Mobile> {
        let mut state = self.state();
        let (next, _) = fitting(&state.value, saved);
        self.write(&mut state, next)
    }

    fn write(&self, state: &mut State, next: Mobile) -> anyhow::Result<Mobile> {
        if state.unread {
            anyhow::bail!("mobile.json can't be read now");
        }
        write_atomic(&self.path, &serde_json::to_vec_pretty(&next)?)?;
        state.value = next.clone();
        Ok(next)
    }
}

/// `base` with every value of `saved` that fits, and whether all did. One this version doesn't
/// know (a choice of a newer one) costs only itself.
fn fitting(base: &Mobile, saved: &Value) -> (Mobile, bool) {
    fn values(v: &Value, path: &mut Vec<String>, out: &mut Vec<Value>) {
        match v {
            Value::Object(o) => {
                for (k, v) in o {
                    path.push(k.clone());
                    values(v, path, out);
                    path.pop();
                }
            }
            v => out.push(
                path.iter()
                    .rev()
                    .fold(v.clone(), |v, key| serde_json::json!({ key: v })),
            ),
        }
    }
    let take = |on: &Mobile, patch: &Value| -> Option<Mobile> {
        let mut json = serde_json::to_value(on).ok()?;
        merge(&mut json, patch);
        serde_json::from_value(json).ok()
    };
    if let Some(all) = take(base, saved) {
        return (all, true);
    }
    let mut each = Vec::new();
    values(saved, &mut Vec::new(), &mut each);
    let mut out = base.clone();
    for one in &each {
        if let Some(next) = take(&out, one) {
            out = next;
        }
    }
    (out, false)
}

/// Whether the core never saved any settings here: then the phone's own defaults are written
/// (see [`first_start`]). The database is asked and not `mobile.json`, because a damaged small
/// file must not cost the settings in the big one. When in doubt it isn't the first start.
pub(crate) fn never_used(db: &Path) -> bool {
    use rusqlite::OpenFlags;
    if !db.exists() {
        return true;
    }
    let saved = || -> rusqlite::Result<bool> {
        let c = rusqlite::Connection::open_with_flags(
            db,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        c.busy_timeout(std::time::Duration::from_millis(500))?;
        let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0));
        // The app may have ended before the first start got anywhere.
        Ok(
            count("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'settings'")?
                > 0
                && count("SELECT count(*) FROM settings WHERE key = 'settings'")? > 0,
        )
    };
    match saved() {
        Ok(saved) => !saved,
        Err(e) => {
            tracing::warn!("can't tell whether this is the first start: {e}");
            false
        }
    }
}

/// Copies a damaged file to `<name>.bad`, or `.bad2` and so on: an older copy may be the better
/// one.
pub(crate) fn keep_aside(path: &Path) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let free = (1..10)
        .map(|n| match n {
            1 => path.with_file_name(format!("{name}.bad")),
            n => path.with_file_name(format!("{name}.bad{n}")),
        })
        .find(|p| !p.exists())
        .unwrap_or_else(|| path.with_file_name(format!("{name}.bad9")));
    std::fs::copy(path, free).map(|_| ())
}

pub(crate) fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) => {
            for (k, v) in p {
                merge(t.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (t, p) => *t = p.clone(),
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        // Half a file would only take space on a full disk.
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `"mobile.tube.pip"` + `true` → `{"mobile": {"tube": {"pip": true}}}`.
pub(crate) fn nested(path: &str, value: Value) -> Value {
    path.rsplit('.')
        .fold(value, |v, key| serde_json::json!({ key: v }))
}

/// The change of one row, with what the desktop's Settings change along with it.
pub(crate) fn whole_patch(path: &str, value: Value) -> Value {
    let mut patch = nested(path, value);
    match path {
        "proxy.onlyFor" => {
            let some = patch["proxy"]["onlyFor"]
                .as_array()
                .is_some_and(|a| !a.is_empty());
            patch["proxy"]["onlyListed"] = some.into();
        }
        // Whoever turns it on again is asked about the originals again.
        "video.remuxToMp4" if patch["video"]["remuxToMp4"] == false => {
            patch["video"]["removeAfterRemux"] = false.into();
        }
        _ => {}
    }
    patch
}

#[cfg(test)]
pub(crate) fn at<'a>(json: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(json, |v, key| v.get(key))
}

/// The language of a system's locale ("cs-CZ") under the name the catalogs and the settings have
/// for it: "id" also for "in-ID" (its old code), "zh" for the simplified script and "zh-TW" for
/// the traditional one. Of more locales the first one's.
pub(crate) fn language_of(locale: &str) -> String {
    let locale = locale.split(',').next().unwrap_or_default();
    let code = locale.trim().to_ascii_lowercase().replace('_', "-");
    let mut parts = code.split('-');
    let base = parts.next().unwrap_or_default();
    match base {
        "in" => "id".into(),
        "zh" => {
            let rest: Vec<&str> = parts.collect();
            let traditional = |p: &&str| matches!(*p, "hant" | "tw" | "hk" | "mo");
            if !rest.contains(&"hans") && rest.iter().any(traditional) {
                "zh-TW".into()
            } else {
                "zh".into()
            }
        }
        b if (2..=3).contains(&b.len()) && b.bytes().all(|b| b.is_ascii_lowercase()) => b.into(),
        _ => "en".into(),
    }
}

/// The first of the system's languages (`locales`, see [`crate::StartConfig::locale`]) that Prism
/// on phones is translated to: the one its texts are in. The apps choose theirs the same way.
pub(crate) fn shown_language(locales: &str) -> &'static str {
    let mut languages = locales.split(',').map(language_of);
    let known = |l: String| match l.as_str() {
        "en" => Some("en"),
        // Slovak readers get Czech rather than English.
        "cs" | "sk" => Some("cs"),
        "es" => Some("es"),
        "id" => Some("id"),
        // The simplified script only.
        "zh" => Some("zh"),
        _ => None,
    };
    languages.find_map(known).unwrap_or("en")
}

/// The subtitles a phone in this language looks for: its own, then English. Sites name them
/// their own ways: YouTube has "es-419" beside "es", and three names for simplified Chinese.
fn subtitles_for(language: &str) -> &'static str {
    match language {
        "cs" => "cs, en.*",
        "es" => "es.*, en.*",
        "id" => "id, en.*",
        "zh" => "zh-Hans, zh-CN, zh, en.*",
        _ => "en.*",
    }
}

/// What a phone starts with where the desktop's defaults don't fit.
pub(crate) fn first_start(download_dir: &str, language: &str) -> Value {
    serde_json::json!({
        "general": {
            // Sharing a link starts it at once.
            "showCaptureDialog": false,
            "launchAtStartup": false,
            // The app offers Undo instead, and still asks where there is none.
            "confirmDelete": false,
        },
        "downloads": {
            "defaultDir": download_dir,
            "maxSimultaneous": 3,
            // What a killed app was downloading goes on by itself.
            "continueOnStart": true,
        },
        "grabber": { "maxPages": 500 },
        "video": {
            "subtitleLangs": subtitles_for(language),
            "autoUpdate": false,
        },
        "torrents": { "seedRatio": 1.0, "seedMinutes": 24 * 60, "uploadLimit": 1 << 20 },
    })
}

// ----- what the apps read ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Theme {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Motion {
    System,
    Full,
    Reduced,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Sounds {
    pub enabled: bool,
    pub on_complete: bool,
    pub on_failed: bool,
    pub on_queue_done: bool,
    pub on_added: bool,
    pub volume: f32,
    /// One of the built-in sounds, or "custom" with [`Self::custom_complete`].
    pub complete_sound: String,
    pub custom_complete: String,
    pub custom_failed: String,
    pub custom_queue: String,
    pub custom_added: String,
}

/// The settings app code acts on. The Settings screen itself works with [`Self::json`].
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AppSettings {
    pub theme: Theme,
    pub accent: String,
    pub custom_accent: String,
    pub saved_colors: Vec<String>,
    pub compact_rows: bool,
    pub motion: Motion,
    pub glass: bool,
    pub lightweight: bool,
    pub ui_scale: u32,
    pub show_categories: bool,
    /// "" = the system's language.
    pub language: String,
    pub onboarding_done: bool,
    pub notifications: bool,
    pub confirm_delete: bool,
    pub use_trash: bool,
    pub ask_before_download: bool,
    pub show_completion: bool,
    pub clipboard_watch: bool,
    pub clipboard_ask: bool,
    pub download_dir: String,
    pub speed_limiter: bool,
    pub speed_limit: u64,
    pub speed_presets: Vec<u64>,
    pub preferred_height: u32,
    pub video_button: bool,
    /// "full", "compact"… as on the desktop.
    pub video_button_style: String,
    pub sounds: Sounds,
    pub mobile: Mobile,
    /// Everything, as the paths of the settings schema see it.
    pub json: String,
    /// What the list opens on: "all" or "unfinished".
    #[uniffi(default = "all")]
    pub start_view: String,
    /// How many links deep "Download a whole page" goes, unless its form says otherwise.
    #[uniffi(default = 2)]
    pub grabber_depth: u32,
}

impl AppSettings {
    pub(crate) fn of(s: &core::Settings, mobile: &Mobile) -> Self {
        Self {
            theme: match s.appearance.theme {
                core::Theme::System => Theme::System,
                core::Theme::Dark => Theme::Dark,
                core::Theme::Light => Theme::Light,
            },
            accent: s.appearance.accent.clone(),
            custom_accent: s.appearance.custom_accent.clone(),
            saved_colors: s.appearance.saved_colors.clone(),
            compact_rows: s.appearance.density == core::Density::Compact,
            motion: if s.appearance.lightweight {
                Motion::Reduced
            } else {
                match s.appearance.motion {
                    core::MotionPref::System => Motion::System,
                    core::MotionPref::Full => Motion::Full,
                    core::MotionPref::Reduced => Motion::Reduced,
                }
            },
            glass: !s.appearance.reduce_transparency && !s.appearance.lightweight,
            lightweight: s.appearance.lightweight,
            ui_scale: s.appearance.ui_scale.clamp(80, 140),
            show_categories: s.appearance.show_categories,
            language: s.general.language.clone(),
            onboarding_done: s.onboarding_done,
            notifications: s.general.notifications,
            confirm_delete: s.general.confirm_delete,
            use_trash: s.general.use_trash,
            ask_before_download: s.general.show_capture_dialog,
            show_completion: s.general.show_completion_dialog,
            clipboard_watch: s.clipboard.monitor,
            clipboard_ask: s.clipboard.ask,
            download_dir: crate::types::path_text(&s.downloads.default_dir),
            speed_limiter: s.downloads.speed_limiter_enabled,
            speed_limit: s.downloads.speed_limit,
            speed_presets: s.downloads.speed_presets.clone(),
            preferred_height: s.video.preferred_height,
            video_button: s.capture.video_button,
            video_button_style: s.capture.video_button_style.clone(),
            sounds: Sounds {
                enabled: s.sounds.enabled,
                on_complete: s.sounds.on_complete,
                on_failed: s.sounds.on_failed,
                on_queue_done: s.sounds.on_queue_done,
                on_added: s.sounds.on_added,
                volume: s.sounds.volume,
                complete_sound: s.sounds.complete_sound.clone(),
                custom_complete: s.sounds.custom_complete.clone(),
                custom_failed: s.sounds.custom_failed.clone(),
                custom_queue: s.sounds.custom_queue.clone(),
                custom_added: s.sounds.custom_added.clone(),
            },
            mobile: mobile.clone(),
            json: full_json(s, mobile).to_string(),
            start_view: s.appearance.start_view.clone(),
            grabber_depth: s.grabber.default_depth,
        }
    }
}

pub(crate) fn full_json(s: &core::Settings, mobile: &Mobile) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    // A phone has one row for it: a list with something in it counts (see `whole_patch`).
    v["proxy"]["onlyFor"] = s.proxy.only().into();
    v["mobile"] = serde_json::to_value(mobile).unwrap_or_default();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path());
        assert!(s.get().tube.pip);
        s.patch(&serde_json::json!({"tube": {"pip": false}, "network": {"policy": "wifiOnly"}}))
            .unwrap();
        let again = Store::open(dir.path()).get();
        assert!(!again.tube.pip);
        assert_eq!(again.network.policy, MobileData::WifiOnly);
        assert_eq!(again.network.ask_above_mb, 100);
    }

    /// Two of the desktop's rows are one here, and what it changes along changes here too.
    #[test]
    fn a_row_changes_what_belongs_to_it() {
        let mut s = core::Settings::default();
        let mut set = |path: &str, value: Value| {
            s.apply_patch(&whole_patch(path, value)).unwrap();
            full_json(&s, &Mobile::default())
        };
        let json = set("proxy.onlyFor", serde_json::json!(["youtube.com"]));
        assert_eq!(json["proxy"]["onlyListed"], true);
        assert_eq!(at(&json, "proxy.onlyFor").unwrap()[0], "youtube.com");
        // A copy of the desktop's settings may have a list that is switched off.
        let json = set("proxy.onlyListed", false.into());
        assert_eq!(json["proxy"]["onlyFor"], serde_json::json!([]));
        set("proxy.onlyFor", serde_json::json!(["a.cz"]));
        let json = set("proxy.onlyFor", serde_json::json!([]));
        assert_eq!(json["proxy"]["onlyListed"], false);
        set("video.remuxToMp4", true.into());
        let json = set("video.removeAfterRemux", true.into());
        assert_eq!(json["video"]["removeAfterRemux"], true);
        set("video.remuxToMp4", false.into());
        let json = set("video.remuxToMp4", true.into());
        assert_eq!(json["video"]["removeAfterRemux"], false);
    }

    #[test]
    fn a_wrong_value_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path());
        assert!(
            s.patch(&serde_json::json!({"player": {"skipSecs": "ten"}}))
                .is_err()
        );
        assert_eq!(s.get().player.skip_secs, 10);
    }

    #[test]
    fn a_damaged_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mobile.json"), b"{\"tube\": {").unwrap();
        assert_eq!(Store::open(dir.path()).get(), Mobile::default());
        assert!(dir.path().join("mobile.json.bad").exists());
    }

    /// A choice from a newer version, a number that became a text: only they are lost.
    #[test]
    fn one_wrong_value_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mobile.json");
        let saved = br#"{"network": {"policy": "wifiOnly", "askAboveMb": 7},
            "battery": {"saver": "sleep", "pauseBelow": 20}, "saveToGallery": "never",
            "player": {"skipSecs": "ten", "remember": false}, "news": {"x": 1}}"#;
        std::fs::write(&file, saved).unwrap();
        let s = Store::open(dir.path()).get();
        assert_eq!(s.network.policy, MobileData::WifiOnly);
        assert_eq!(s.network.ask_above_mb, 7);
        assert_eq!(s.battery.saver, SaverMode::Continue);
        assert_eq!(s.battery.pause_below, 20);
        assert_eq!(s.player.skip_secs, 10);
        assert!(!s.player.remember);
        let aside = dir.path().join("mobile.json.bad");
        assert_eq!(std::fs::read(&aside).unwrap(), saved);
        // Damaged once more: the first copy stays.
        std::fs::write(&file, b"[]").unwrap();
        Store::open(dir.path());
        assert_eq!(std::fs::read(&aside).unwrap(), saved);
        assert!(dir.path().join("mobile.json.bad2").exists());
    }

    /// Here a folder stands for a file the system doesn't let the app read right now.
    #[test]
    fn a_file_that_cannot_be_read_now_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mobile.json");
        std::fs::create_dir(&file).unwrap();
        let s = Store::open(dir.path());
        assert!(s.patch(&serde_json::json!({"haptics": false})).is_err());
        assert!(file.is_dir());
        std::fs::remove_dir(&file).unwrap();
        std::fs::write(&file, br#"{"network": {"policy": "wifiOnly"}}"#).unwrap();
        assert_eq!(s.get().network.policy, MobileData::WifiOnly);
        let next = s.patch(&serde_json::json!({"haptics": false})).unwrap();
        assert_eq!(next.network.policy, MobileData::WifiOnly);
    }

    #[test]
    fn only_a_database_without_settings_is_a_first_start() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("prism.db");
        assert!(never_used(&db));
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("CREATE TABLE downloads (id TEXT)").unwrap();
        assert!(never_used(&db));
        c.execute_batch(
            "CREATE TABLE settings (key TEXT, value TEXT);
             INSERT INTO settings VALUES ('conditions', '{}');",
        )
        .unwrap();
        assert!(never_used(&db));
        c.execute_batch("INSERT INTO settings VALUES ('settings', '{}');")
            .unwrap();
        assert!(!never_used(&db));
        drop(c);
        std::fs::write(
            &db,
            b"not a database, but longer than its header is supposed to be",
        )
        .unwrap();
        assert!(!never_used(&db));
    }

    #[test]
    fn paths_become_patches() {
        assert_eq!(
            nested("mobile.tube.pip", true.into()),
            serde_json::json!({"mobile": {"tube": {"pip": true}}})
        );
    }

    /// The first start's values fit the core's settings, so a renamed key is noticed.
    #[test]
    fn first_start_values_are_taken() {
        let mut s = core::Settings::default();
        s.apply_patch(&first_start("/x/Prism", "cs")).unwrap();
        assert!(!s.general.show_capture_dialog && !s.general.confirm_delete);
        assert!(s.general.use_trash);
        assert!(s.downloads.continue_on_start);
        assert_eq!(s.downloads.max_simultaneous, 3);
        assert_eq!(s.grabber.max_pages, 500);
        assert_eq!(s.video.subtitle_langs, "cs, en.*");
    }

    #[test]
    fn a_locale_says_its_language() {
        for (locale, language) in [
            ("cs-CZ", "cs"),
            ("cs", "cs"),
            ("es-419", "es"),
            ("es_MX", "es"),
            ("id-ID", "id"),
            // Android's old code for Indonesian.
            ("in-ID", "id"),
            ("zh", "zh"),
            ("zh-CN", "zh"),
            ("zh-SG", "zh"),
            ("zh-Hans-CN", "zh"),
            ("zh-Hans-HK", "zh"),
            ("zh-Hant-TW", "zh-TW"),
            ("zh-TW", "zh-TW"),
            ("zh_HK", "zh-TW"),
            ("zh-MO", "zh-TW"),
            ("sk-SK", "sk"),
            // Not Finnish.
            ("fil-PH", "fil"),
            ("", "en"),
            ("C", "en"),
            ("ž", "en"),
        ] {
            assert_eq!(language_of(locale), language, "{locale}");
        }
    }

    #[test]
    fn the_shown_language_is_the_first_known_one() {
        for (locales, language) in [
            ("cs-CZ", "cs"),
            ("sk-SK,de-DE", "cs"),
            ("de-DE,es-ES,en-US", "es"),
            ("zh-Hant-TW,in-ID,en-US", "id"),
            ("fr-FR, zh-Hans-CN", "zh"),
            ("en-US,cs-CZ", "en"),
            ("de-DE", "en"),
            ("", "en"),
        ] {
            assert_eq!(shown_language(locales), language, "{locales}");
        }
        // Subtitles and translations are in the favourite one, also when Prism isn't in it.
        assert_eq!(language_of("de-DE,cs-CZ"), "de");
    }

    /// The own language first, then English, by the names sites have for them.
    #[test]
    fn subtitles_start_with_the_own_language() {
        let first = |locale: &str| {
            let mut s = core::Settings::default();
            s.apply_patch(&first_start("/x/Prism", &language_of(locale)))
                .unwrap();
            s.video.subtitle_langs
        };
        assert_eq!(first("es-MX"), "es.*, en.*");
        assert_eq!(first("in-ID"), "id, en.*");
        assert_eq!(first("zh-Hans-CN"), "zh-Hans, zh-CN, zh, en.*");
        assert_eq!(first("zh-Hant-TW"), "en.*");
        assert_eq!(first("de-DE"), "en.*");
        assert_eq!(first("sk-SK"), "en.*");
    }

    /// Saved by a version before it, and turned on.
    #[test]
    fn keeping_awake_starts_off_and_stays_as_set() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mobile.json");
        std::fs::write(
            &file,
            br#"{"background": {"mode": "system", "liveActivity": false}}"#,
        )
        .unwrap();
        let s = Store::open(dir.path());
        assert!(!s.get().background.keep_awake);
        assert_eq!(s.get().background.mode, BackgroundMode::System);
        let patch = nested("mobile.background.keepAwake", true.into());
        s.patch(&patch["mobile"]).unwrap();
        let again = Store::open(dir.path()).get().background;
        assert!(again.keep_awake && !again.live_activity);
        assert!(!dir.path().join("mobile.json.bad").exists());
    }
}
