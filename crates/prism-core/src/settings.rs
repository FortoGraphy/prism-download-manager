//! Typed application settings.
//!
//! Settings are stored as one JSON document in the `settings` table. Every field
//! has a default (`#[serde(default)]`), so older or partial documents always load
//! and newly added options pick up sensible values.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub general: General,
    pub appearance: Appearance,
    pub downloads: Downloads,
    pub connection: Connection,
    /// Uploading finished torrents, and how their session talks to the network.
    pub torrents: Torrents,
    pub proxy: Proxy,
    pub capture: Capture,
    pub sounds: Sounds,
    pub clipboard: Clipboard,
    pub grabber: Grabber,
    pub antivirus: Antivirus,
    /// Extracting finished archives (#339, #345).
    pub archives: ArchiveSettings,
    pub video: Video,
    pub hugging_face: HuggingFace,
    /// AI agents (MCP) and scripts controlling Prism (#232).
    pub automation: Automation,
    /// Prism Send: files and text to nearby devices.
    pub send: SendSettings,
    /// Notes from Prism's authors, shown now and then (`announcements.rs`).
    pub announcements: AnnouncementSettings,
    /// Sites left out of Settings › Statistics, with their subdomains (PR #380). Their history
    /// is kept, and comes back when a site is taken off the list.
    pub hidden_statistics_sites: Vec<String>,
    pub shortcuts: BTreeMap<String, String>,
    pub onboarding_done: bool,
    /// The app version whose "What's new" the user has seen ("" before 1.1.0).
    pub last_seen_version: String,
}

/// Announcements from Prism's authors.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct AnnouncementSettings {
    /// Prism asks for them and shows the new ones.
    pub enabled: bool,
    /// The ids of those already shown, newest last.
    pub seen: Vec<String>,
}

impl Default for AnnouncementSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            seen: Vec::new(),
        }
    }
}

/// Prism Send: files and text to and from nearby devices on the same network. It listens only
/// while its window is open.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct SendSettings {
    /// This device's name for the others ("" until a ready-made one is picked on first use).
    pub alias: String,
    /// Where received files go ("" = `Prism Send` in the download folder).
    pub folder: String,
    /// Received files also show up in the download list.
    pub add_to_list: bool,
    /// Devices whose files come in without asking.
    pub favourites: Vec<SendFavourite>,
    /// Asked of every sender when not empty.
    pub pin: String,
    /// Big files to another Prism go over several connections at once.
    pub fast: bool,
}

impl Default for SendSettings {
    fn default() -> Self {
        Self {
            alias: String::new(),
            folder: String::new(),
            add_to_list: true,
            favourites: Vec::new(),
            pin: String::new(),
            fast: true,
        }
    }
}

impl SendSettings {
    /// The folder received files go to.
    pub fn receive_dir(&self, downloads: &Downloads) -> PathBuf {
        if self.folder.trim().is_empty() {
            downloads.default_dir.join("Prism Send")
        } else {
            PathBuf::from(self.folder.trim())
        }
    }
}

/// A device whose files are accepted without asking, known by its certificate.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SendFavourite {
    pub fingerprint: String,
    /// Its name when it was added (shown while it's away).
    pub alias: String,
}

/// AI agents and scripts controlling Prism (#232): `prism-native-host mcp` (an MCP server) and
/// its commands (`add`, `list`, ...) talk to the running app; see `manager::control`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Automation {
    /// Off until turned on in Settings; until then they only learn that it's off.
    pub enabled: bool,
}

/// Downloading models from Hugging Face (see `crate::huggingface`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct HuggingFace {
    /// The server: "" = `HF_ENDPOINT` if it is set, else huggingface.co. Otherwise a URL like
    /// `https://hf-mirror.com`.
    pub endpoint: String,
    /// Access token for gated and private models ("" = the one `hf auth login` saved, if any).
    /// Sent only to the server above, never to the download servers it redirects to.
    pub token: String,
    /// Where models go, each in `<owner>/<name>` below it ("" = `Models` in the download folder).
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct General {
    pub launch_at_startup: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    /// No icon in the notification area. Prism otherwise behaves as usual, so it can still wait
    /// in the background and starting it again brings the window back.
    pub hide_tray_icon: bool,
    /// Show the "Download File" dialog for downloads captured from the browser.
    pub show_capture_dialog: bool,
    /// With the dialog on: a file from the browser that has a category (not Other) starts at once
    /// into that category's folder, without the dialog (#183).
    pub skip_dialog_for_categorized: bool,
    /// Show the per-download progress window when a download starts.
    pub show_progress_window: bool,
    /// Only while the main window is closed or minimized (#108): with the list on screen the
    /// download shows there.
    pub progress_window_in_background_only: bool,
    pub show_completion_dialog: bool,
    /// Only while the main window is closed or minimized (#224), like the progress window: with
    /// the list on screen the finished download shows there, with a notification.
    pub completion_window_in_background_only: bool,
    /// Not for downloads that belong to a queue (#479): those finish with a notification.
    pub no_completion_window_for_queues: bool,
    pub notifications: bool,
    pub confirm_delete: bool,
    /// Move deleted items to Trash (restorable) instead of forgetting them.
    pub use_trash: bool,
    /// Look for new Prism versions on start and every few hours.
    pub check_updates: bool,
    /// Finished downloads whose file was deleted from the computer leave the list (off by default).
    pub remove_deleted_files: bool,
    /// Finished downloads leave the list this many days after they finished (0 = never, #224);
    /// their files stay, and so do downloads kept with "Keep in list".
    pub remove_finished_after_days: u32,
    /// Finished downloads leave the list a few seconds after they finish (#492), whatever the
    /// number of days above says. The same downloads stay.
    pub remove_finished_at_once: bool,
    /// UI language code ("en", "cs", "de", "el", "es", "fa", "fr", "it", "id", "ja", "pl", "pt", "ru", "tr", "uk", "vi", "zh", "zh-TW", "ar"); empty =
    /// the system's language.
    pub language: String,
    /// Calendar used for dates and date pickers when the UI language is Persian.
    pub calendar: Calendar,
    /// macOS (#34): no Dock icon while Prism waits in the menu bar (it's back while the main
    /// window is open).
    pub hide_dock_icon: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Calendar {
    #[default]
    Jalali,
    Gregorian,
}

impl Default for General {
    fn default() -> Self {
        Self {
            launch_at_startup: true,
            start_minimized: false,
            close_to_tray: true,
            hide_tray_icon: false,
            show_capture_dialog: true,
            skip_dialog_for_categorized: false,
            show_progress_window: false,
            progress_window_in_background_only: false,
            show_completion_dialog: true,
            completion_window_in_background_only: false,
            no_completion_window_for_queues: false,
            notifications: true,
            confirm_delete: true,
            use_trash: true,
            check_updates: true,
            remove_deleted_files: false,
            remove_finished_after_days: 0,
            remove_finished_at_once: false,
            language: String::new(),
            calendar: Calendar::default(),
            hide_dock_icon: false,
        }
    }
}

impl General {
    /// Whether the main window opens when Prism starts. "Start minimized" and starting in the
    /// background (autostart) keep it closed; a hidden tray icon is no reason to open it, since
    /// starting Prism again brings the window back (single instance).
    pub fn starts_with_main_window(&self, background: bool) -> bool {
        !self.start_minimized && !background
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MotionPref {
    #[default]
    System,
    Full,
    Reduced,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Appearance {
    pub theme: Theme,
    /// A preset's name, or "custom" for [`Self::custom_accent`].
    pub accent: String,
    /// The colour picked for the custom accent (`#rrggbb`).
    pub custom_accent: String,
    /// Colours kept in the accent picker ("Save colour"), newest first.
    pub saved_colors: Vec<String>,
    pub density: Density,
    pub motion: MotionPref,
    /// Replace backdrop blur by solid tinted surfaces (slow GPUs / preference).
    pub reduce_transparency: bool,
    /// Use the OS window material (Mica / vibrancy) behind the window.
    pub window_material: bool,
    /// The system's own title bar and window frame instead of Prism's (#236). Not for the mini
    /// window and the drop zone, which are small floating panels.
    pub system_title_bar: bool,
    /// Lightweight mode (#396), for older graphics cards and slow PCs: no glass, window material,
    /// shadows or animations, whatever the settings above say. Off by default.
    pub lightweight: bool,
    /// The windows are drawn without the graphics card (#566, #568): for a driver that leaves them
    /// empty or takes hundreds of MB. Read before the web view starts, so a change needs a restart.
    pub software_rendering: bool,
    pub visible_columns: Vec<String>,
    /// Just the download list: no sidebar, details pane or tips (like a classic download manager).
    pub compact_view: bool,
    /// The sidebar's Categories section (#146). Hidden, downloads still get a category; with
    /// "Sort into category folders" off too, everything goes into the main folder (#180).
    pub show_categories: bool,
    /// The list Prism opens on: "all" or "unfinished" (#213).
    pub start_view: String,
    /// Toolbar buttons hidden in Settings › Appearance (#224, #222), by id ("model", "mini"…).
    pub hidden_tools: Vec<String>,
    /// Sidebar sections hidden in Settings › Appearance (#224), by id ("queues", "tools",
    /// "grabber"). Categories have their own setting, `show_categories`.
    pub hidden_sidebar: Vec<String>,
    /// Interface size in percent (#86): every window's page is zoomed by it, apart from the
    /// system's display scaling. See [`Self::ui_zoom`].
    pub ui_scale: u32,
    /// The name of an installed font for the interface (#475). Empty: Prism's own (Inter).
    pub ui_font: String,
}

impl Appearance {
    /// The zoom of every window's page (#86): `ui_scale` as a factor, kept to 80–200 %.
    pub fn ui_zoom(&self) -> f64 {
        f64::from(self.ui_scale.clamp(80, 200)) / 100.0
    }

    /// Whether the OS material (Mica / vibrancy) goes behind the window: lightweight mode (#396)
    /// turns it off.
    pub fn material(&self) -> bool {
        self.window_material && !self.lightweight
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            accent: "prism".into(),
            custom_accent: String::new(),
            saved_colors: Vec::new(),
            density: Density::Comfortable,
            motion: MotionPref::System,
            reduce_transparency: false,
            window_material: true,
            system_title_bar: false,
            lightweight: false,
            software_rendering: false,
            visible_columns: [
                "name", "size", "status", "progress", "speed", "eta", "added",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            compact_view: false,
            show_categories: true,
            start_view: "all".into(),
            hidden_tools: Vec::new(),
            hidden_sidebar: Vec::new(),
            ui_scale: 100,
            ui_font: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConflictAction {
    #[default]
    Ask,
    Rename,
    Overwrite,
}

/// What the secondary button in a download dialog does.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SecondaryDownloadAction {
    #[default]
    Later,
    QueuePicker,
    Queue {
        queue_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Downloads {
    /// Root folder; category sub-folders live below it unless overridden.
    pub default_dir: PathBuf,
    /// Put files into per-category sub-folders (Video, Music, ...).
    pub use_category_folders: bool,
    pub secondary_action: SecondaryDownloadAction,
    pub default_connections: u8,
    pub max_connections: u8,
    pub conflict: ConflictAction,
    pub max_retries: u32,
    /// Most downloads running at once, queues included (0 = no limit). The rest wait as
    /// queued and start as others finish (#112).
    pub max_simultaneous: u32,
    /// Global speed limit in bytes/s used when the limiter is switched on.
    pub speed_limit: u64,
    pub speed_limiter_enabled: bool,
    /// Prism starts with the limiter off, even if it was on when it closed (#478).
    pub limiter_off_on_start: bool,
    /// Limits offered by the status bar's Limit menu, fastest first.
    pub speed_presets: Vec<u64>,
    /// Start again what was downloading (or waiting in a queue) when Prism closed (#213).
    pub continue_on_start: bool,
    /// Folders downloads were saved to lately, newest first (the save-folder menus, #212).
    pub recent_dirs: Vec<String>,
    pub verify_checksums: bool,
    /// Start downloads added from the browser immediately when no dialog is shown.
    pub auto_start: bool,
    /// Give a finished file the server's date (HTTP Last-Modified, FTP MDTM) instead of the time of
    /// the download (#116).
    pub use_server_timestamp: bool,
    /// Mark finished files as downloaded from the internet (Windows' Mark of the Web, #348).
    pub mark_of_the_web: bool,
    /// Open a finished file of a type in [`Self::open_types`] with its app (#391). The Download
    /// File and Download Video windows can turn it on or off for one download.
    pub open_when_finished: bool,
    /// Extensions [`Self::open_when_finished`] opens ("pdf"), without dots. Programs and scripts
    /// are never opened, whatever is here (see [`never_opens`]).
    pub open_types: Vec<String>,
}

impl Default for Downloads {
    fn default() -> Self {
        Self {
            default_dir: crate::paths::default_download_dir(),
            use_category_folders: true,
            secondary_action: SecondaryDownloadAction::default(),
            default_connections: 8,
            max_connections: 32,
            conflict: ConflictAction::Ask,
            max_retries: 20,
            max_simultaneous: 0,
            speed_limit: 5 * 1024 * 1024,
            speed_limiter_enabled: false,
            limiter_off_on_start: false,
            speed_presets: vec![10 << 20, 2 << 20, 256 << 10],
            continue_on_start: false,
            recent_dirs: Vec::new(),
            verify_checksums: true,
            auto_start: true,
            use_server_timestamp: false,
            mark_of_the_web: true,
            open_when_finished: false,
            open_types: vec!["pdf".into()],
        }
    }
}

impl Downloads {
    /// Whether "Open when finished" covers files named like `file_name`: on, its type listed, and
    /// not a type that is never opened.
    pub fn opens_type(&self, file_name: &str) -> bool {
        let ext = extension(file_name);
        self.open_when_finished
            && !ext.is_empty()
            && !never_opens(file_name)
            && self
                .open_types
                .iter()
                .any(|t| t.trim().trim_start_matches('.').eq_ignore_ascii_case(&ext))
    }
}

/// File types "Open when finished" never opens (#391): programs, installers, scripts, shortcuts
/// and anything else the system would run rather than show. The UI's list editor refuses them
/// too (`app/src/lib/openTypes.ts` has the same list).
#[rustfmt::skip]
pub const NEVER_OPEN: &[&str] = &[
    // Windows programs, installers and what runs them.
    "exe", "com", "scr", "pif", "cpl", "msc", "msi", "msp", "mst", "msix", "msixbundle", "appx",
    "appxbundle", "appinstaller", "application", "appref-ms", "gadget", "dll", "ocx", "sys", "drv",
    "efi",
    // Scripts and the shell.
    "bat", "cmd", "ps1", "psm1", "psd1", "ps1xml", "psc1", "psc2", "vbs", "vbe", "js", "jse",
    "wsf", "wsh", "wsc", "ws", "hta", "sct", "shb", "shs", "msh", "msh1", "msh2", "mshxml",
    "msh1xml", "msh2xml", "py", "pyw", "pyc", "pyz", "pl", "rb", "php", "lua", "tcl", "jar",
    "class", "sh", "bash", "zsh", "ksh", "csh", "fish", "command", "tool", "run", "bin", "out",
    "elf", "so", "dylib",
    // Shortcuts, settings and links that run something.
    "lnk", "url", "website", "scf", "inf", "ins", "isp", "reg", "library-ms", "searchconnector-ms",
    "settingcontent-ms", "diagcab", "xbap", "xll", "chm", "hlp", "desktop", "webloc", "inetloc",
    "fileloc",
    // macOS and Linux apps and installers.
    "app", "dmg", "pkg", "mpkg", "prefpane", "kext", "workflow", "action", "scpt", "applescript",
    "terminal", "deb", "rpm", "appimage", "flatpak", "flatpakref", "snap", "apk", "apks", "xapk",
    // Disk images, which open by being mounted.
    "iso", "img", "vhd", "vhdx",
];

/// Whether "Open when finished" must never open a file named like this (no type at all
/// included: macOS runs such files in the Terminal).
pub fn never_opens(file_name: &str) -> bool {
    let ext = extension(file_name);
    ext.is_empty() || NEVER_OPEN.contains(&ext.as_str())
}

/// The lower-case extension of a file name ("" for none).
fn extension(file_name: &str) -> String {
    let name = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_name)
        .trim_end_matches(['.', ' ']);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Settings › Downloads › Archives (#339, #345).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ArchiveSettings {
    /// Extract a finished archive (ZIP, 7z, RAR, tar…) into a folder next to it.
    pub auto_extract: bool,
    /// Delete the archive once every file in it was extracted.
    pub delete_after: bool,
    /// Passwords tried, in this order, for encrypted archives.
    pub passwords: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum HttpVersion {
    /// One TCP connection per segment (fastest for bulk transfers).
    #[default]
    Http1,
    /// Allow HTTP/2 when the server offers it.
    Auto,
    /// Experimental QUIC transport (requires a build with the `http3` feature).
    Http3,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Connection {
    /// Empty → engine default (a current desktop browser UA).
    pub user_agent: String,
    pub connect_timeout_secs: u64,
    pub read_timeout_secs: u64,
    pub http_version: HttpVersion,
    /// Upper bound of simultaneous connections to one host across all downloads (0 = unlimited).
    pub max_connections_per_host: u32,
    /// Trackers added to every torrent next to its own (#175), as the user typed them; see
    /// [`Connection::extra_trackers`].
    pub torrent_trackers: Vec<String>,
    /// The port other peers call Prism on (0 = Prism's own choice). Read when the torrent
    /// session starts.
    pub torrent_port: u16,
    /// Where torrents are saved ("" = by category, like everything else, #456).
    pub torrent_folder: String,
    /// `.torrent` files that appear in this folder are added by themselves ("" = off, #419).
    pub torrent_watch: String,
    /// A torrent with several files saves them straight into its save folder instead of a folder
    /// of its own (#487), unless something there already has one of their names.
    pub torrent_no_folder: bool,
}

/// Torrents. What isn't here is in [`Connection`], where it has always been.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Torrents {
    /// A finished torrent goes on uploading to others ("seeding"). Off, it leaves the session.
    pub seed: bool,
    /// It stops once it has given this many times its size (0 = no limit).
    pub seed_ratio: f64,
    /// It stops after this many minutes of uploading (0 = no limit).
    pub seed_minutes: u32,
    /// Bytes/s all torrents upload together, also while downloading (0 = no limit). The limiter
    /// of all downloads counts too.
    pub upload_limit: u64,
    /// Most peers of one torrent (0 = the session's own, 128); for torrents started from now on.
    pub max_peers: u32,
    /// Finds peers without a tracker. This and the next two are read when the torrent session
    /// starts.
    pub dht: bool,
    /// Asks the router to open the port other peers call Prism on.
    pub upnp: bool,
    /// Finds peers on the local network.
    pub local_discovery: bool,
}

impl Default for Torrents {
    fn default() -> Self {
        Self {
            seed: false,
            seed_ratio: 0.0,
            seed_minutes: 0,
            upload_limit: 0,
            max_peers: 0,
            dht: true,
            upnp: true,
            local_discovery: true,
        }
    }
}

impl Connection {
    /// The torrent trackers that are tracker addresses (udp, http(s) or ws(s) URLs), each once.
    pub fn extra_trackers(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for t in &self.torrent_trackers {
            let t = t.trim();
            let ok = url::Url::parse(t).is_ok_and(|u| {
                matches!(u.scheme(), "udp" | "http" | "https" | "ws" | "wss") && u.host().is_some()
            });
            if ok && !out.iter().any(|o| o == t) {
                out.push(t.to_string());
            }
        }
        out
    }
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            user_agent: String::new(),
            connect_timeout_secs: 15,
            read_timeout_secs: 30,
            http_version: HttpVersion::Http1,
            max_connections_per_host: 0,
            torrent_trackers: Vec::new(),
            torrent_port: 0,
            torrent_folder: String::new(),
            torrent_watch: String::new(),
            torrent_no_folder: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    None,
    #[default]
    System,
    Http,
    Socks5,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Proxy {
    pub mode: ProxyMode,
    /// `host:port` or full URL.
    pub address: String,
    pub username: String,
    pub password: String,
    /// Hosts that bypass the proxy (wildcards allowed).
    pub bypass: Vec<String>,
    /// Only the hosts in [`Self::only_for`] use the proxy (#486).
    pub only_listed: bool,
    pub only_for: Vec<String>,
    /// A SOCKS5 proxy carries the torrents' connections to peers too (#363). Read when the
    /// torrent session starts.
    pub torrents: bool,
}

impl Proxy {
    /// The only hosts that use the proxy; empty = all of them.
    pub fn only(&self) -> &[String] {
        if self.only_listed {
            &self.only_for
        } else {
            &[]
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BypassKey {
    #[default]
    Alt,
    Ctrl,
    Shift,
    None,
}

/// Browser capture rules (sent to the extension on `hello`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Capture {
    pub enabled: bool,
    pub extensions: Vec<String>,
    pub mime_types: Vec<String>,
    /// Sites (wildcards) whose downloads are never captured.
    pub excluded_sites: Vec<String>,
    /// Do not capture files smaller than this (KiB, 0 = no minimum).
    pub min_size_kb: u64,
    pub bypass_key: BypassKey,
    /// Invert the key (#191): the browser keeps every download unless the key is held on the click.
    pub hold_to_capture: bool,
    pub video_button: bool,
    /// "full" (the "Download" pill) or "compact" (a small round Prism button, #215).
    pub video_button_style: String,
    /// Show the floating button only for videos at least this many seconds long (0 = always).
    pub video_min_duration_secs: u32,
    /// The sites whose browser session Prism takes (#268): the cookies and the `Cookie` and
    /// `Authorization` headers the extension sends along, for files that need you signed in.
    pub browser_session: SessionSharing,
    /// The sites for [`SessionSharing::Sites`], written like [`Self::excluded_sites`].
    pub session_sites: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SessionSharing {
    #[default]
    All,
    Sites,
    Off,
}

pub const DEFAULT_CAPTURE_EXTENSIONS: &[&str] = &[
    // Split archives: file.7z.001, file.zip.002 (#277).
    "0??", "3gp", "7z", "aac", "ace", "aif", "aiff", "apk", "appimage", "arj", "asf", "avi", "bin",
    "bz2", "cab", "deb", "dmg", "exe", "flac", "flv", "gz", "gzip", "img", "iso", "lzh", "m4a",
    "m4v", "mkv", "mov", "mp3", "mp4", "mpa", "mpe", "mpeg", "mpg", "msi", "msix", "msu", "ogg",
    "ogv", "opus", "pdf", "pkg", "ppt", "pptx", "qt", "r00", "r01", "ra", "rar", "rm", "rmvb",
    "rpm", "sea", "sit", "sitx", "tar", "tgz", "tif", "tiff", "torrent", "wav", "webm", "wma",
    "wmv", "xz", "z", "zip", "zst",
];

impl Capture {
    /// "Capture only with the key" (#191) is in effect: with no key there is nothing to hold.
    pub fn holds_to_capture(&self) -> bool {
        self.hold_to_capture && self.bypass_key != BypassKey::None
    }
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            enabled: true,
            extensions: DEFAULT_CAPTURE_EXTENSIONS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            mime_types: [
                "application/octet-stream",
                "application/zip",
                "application/x-msdownload",
                "application/x-rar-compressed",
                "application/x-7z-compressed",
                "application/vnd.rar",
                "application/x-iso9660-image",
                "application/x-bittorrent",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            excluded_sites: vec![
                "*.update.microsoft.com".into(),
                "*.windowsupdate.com".into(),
                "accounts.google.com".into(),
            ],
            min_size_kb: 0,
            bypass_key: BypassKey::Alt,
            hold_to_capture: false,
            video_button: true,
            video_button_style: "full".into(),
            video_min_duration_secs: 0,
            browser_session: SessionSharing::All,
            session_sites: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Sounds {
    pub enabled: bool,
    pub on_complete: bool,
    pub on_failed: bool,
    pub on_queue_done: bool,
    /// When a download is added to the list (#443), off unless asked for.
    pub on_added: bool,
    pub volume: f32,
    /// The "download complete" sound: "classic", one of the app's `complete-<id>.wav`, or
    /// "custom" for `custom_complete`.
    pub complete_sound: String,
    /// Sound files of the user's own (#67), "" for Prism's: the complete one plays when
    /// `complete_sound` is "custom" (so it can be kept while trying the others).
    pub custom_complete: String,
    pub custom_failed: String,
    pub custom_queue: String,
    pub custom_added: String,
}

/// Audio files a sound of one's own can be.
pub const SOUND_FILE_EXTENSIONS: &[&str] =
    &["wav", "mp3", "ogg", "oga", "flac", "m4a", "aac", "opus"];

impl Sounds {
    /// The user's own file for `kind` ("complete", "failed", "queue", "added"), if one is set; for
    /// "complete", `complete_sound` (the setting, or another one being previewed) picks it.
    pub fn custom_file(&self, kind: &str, complete_sound: &str) -> Option<&str> {
        let f = match kind {
            "failed" => &self.custom_failed,
            "queue" => &self.custom_queue,
            "added" => &self.custom_added,
            _ if complete_sound == "custom" => &self.custom_complete,
            _ => return None,
        };
        (!f.trim().is_empty()).then_some(f.as_str())
    }

    /// Whether `path` is one of the user's own sound files (the only files Prism reads to play).
    pub fn is_custom_file(&self, path: &str) -> bool {
        !path.trim().is_empty()
            && [
                &self.custom_complete,
                &self.custom_failed,
                &self.custom_queue,
                &self.custom_added,
            ]
            .iter()
            .any(|f| f.as_str() == path)
    }
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            enabled: true,
            on_complete: true,
            on_failed: true,
            on_queue_done: true,
            on_added: false,
            volume: 0.6,
            complete_sound: "classic".into(),
            custom_complete: String::new(),
            custom_failed: String::new(),
            custom_queue: String::new(),
            custom_added: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Clipboard {
    pub monitor: bool,
    /// Ask before adding (`true`) or add silently into the capture dialog flow.
    pub ask: bool,
}

impl Default for Clipboard {
    fn default() -> Self {
        Self {
            monitor: true,
            ask: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Grabber {
    pub default_depth: u32,
    pub max_pages: u32,
    pub concurrent_requests: u32,
    pub respect_robots: bool,
}

impl Default for Grabber {
    fn default() -> Self {
        Self {
            default_depth: 2,
            max_pages: 2000,
            concurrent_requests: 6,
            respect_robots: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AntivirusKind {
    #[default]
    Auto,
    Defender,
    ClamAv,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Antivirus {
    pub enabled: bool,
    pub kind: AntivirusKind,
    /// Executable for `Custom`.
    pub command: String,
    /// Arguments for `Custom`; `{file}` is replaced by the downloaded file path.
    pub args: String,
    /// Only scan these extensions (empty = all files).
    pub extensions: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SponsorBlock {
    #[default]
    Off,
    Mark,
    Remove,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Video {
    pub ytdlp_path: String,
    pub ffmpeg_path: String,
    pub auto_update: bool,
    /// Preferred max height ("best" = 0).
    pub preferred_height: u32,
    /// Codec picked when a video has several at the same quality: "av1", "vp9", "h264", or
    /// empty for Prism's usual order (#152).
    pub preferred_codec: String,
    pub container: String,
    /// Finished `.ts` and `.mkv` files become `.mp4`, without encoding again (#437).
    pub remux_to_mp4: bool,
    /// ...and the original is deleted once the MP4 is checked.
    pub remove_after_remux: bool,
    pub audio_format: String,
    pub embed_subtitles: bool,
    /// Also keep the subtitles as files next to the video (`.srt`/`.vtt`, #108).
    pub write_subtitles: bool,
    /// "srt" (what almost every player reads) or "original" (as the site serves them).
    pub subtitle_format: String,
    pub subtitle_langs: String,
    /// When a video has no subtitles in those languages, take the site's machine-made ones
    /// (YouTube's automatic captions, #257).
    pub auto_subtitles: bool,
    pub embed_thumbnail: bool,
    pub embed_metadata: bool,
    pub embed_chapters: bool,
    pub sponsorblock: SponsorBlock,
    /// Use our multi-connection engine for plain HTTP formats.
    pub accelerate: bool,
    /// Browser to read cookies from for sites that need login ("" = none).
    pub cookies_from_browser: String,
    pub file_template: String,
    /// Start the file names of playlist videos with their position ("01 - Title").
    pub number_playlist_videos: bool,
    /// Put a playlist's videos in a folder named after the playlist (#375).
    pub playlist_folder: bool,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            ytdlp_path: String::new(),
            ffmpeg_path: String::new(),
            auto_update: true,
            preferred_height: 1080,
            preferred_codec: String::new(),
            container: "mp4".into(),
            remux_to_mp4: false,
            remove_after_remux: false,
            audio_format: "m4a".into(),
            embed_subtitles: false,
            write_subtitles: false,
            subtitle_format: "srt".into(),
            subtitle_langs: "en.*".into(),
            auto_subtitles: false,
            embed_thumbnail: true,
            embed_metadata: true,
            embed_chapters: true,
            sponsorblock: SponsorBlock::Off,
            accelerate: true,
            cookies_from_browser: String::new(),
            file_template: "%(title)s [%(id)s].%(ext)s".into(),
            number_playlist_videos: false,
            playlist_folder: false,
        }
    }
}

impl Settings {
    /// Saved settings. A value this version doesn't know (from a newer Prism, or a damaged one)
    /// takes its default and no other value with it.
    pub fn from_saved(json: &str) -> Self {
        let e = match serde_json::from_str(json) {
            Ok(settings) => return settings,
            Err(e) => e,
        };
        tracing::error!("some settings can't be read: {e}");
        let mut settings = Self::default();
        let saved = serde_json::from_str::<serde_json::Value>(json).unwrap_or_default();
        for (name, group) in saved.as_object().into_iter().flatten() {
            if settings
                .apply_patch(&serde_json::json!({ name: group }))
                .is_ok()
            {
                continue;
            }
            for (key, value) in group.as_object().into_iter().flatten() {
                let _ = settings.apply_patch(&serde_json::json!({ name: { key: value } }));
            }
        }
        settings
    }

    /// Merge a partial JSON patch (as sent by the settings UI) into these settings.
    pub fn apply_patch(&mut self, patch: &serde_json::Value) -> Result<(), serde_json::Error> {
        let mut current = serde_json::to_value(&*self)?;
        merge_json(&mut current, patch);
        *self = serde_json::from_value(current)?;
        Ok(())
    }
}

fn merge_json(target: &mut serde_json::Value, patch: &serde_json::Value) {
    match (target, patch) {
        (serde_json::Value::Object(t), serde_json::Value::Object(p)) => {
            for (k, v) in p {
                merge_json(t.entry(k.clone()).or_insert(serde_json::Value::Null), v);
            }
        }
        (t, p) => *t = p.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_documents_fill_defaults() {
        let s: Settings =
            serde_json::from_str(r#"{"downloads":{"defaultConnections":16}}"#).unwrap();
        assert_eq!(s.downloads.default_connections, 16);
        assert_eq!(s.downloads.max_connections, 32);
        assert_eq!(s.downloads.secondary_action, SecondaryDownloadAction::Later);
        assert!(!s.general.hide_tray_icon);
        assert!(s.hidden_statistics_sites.is_empty());
        assert!(s.capture.extensions.iter().any(|e| e == "zip"));
    }

    #[test]
    fn one_unknown_value_does_not_reset_the_other_settings() {
        let mut changed = Settings::default();
        changed.downloads.default_connections = 16;
        changed.downloads.max_retries = 3;
        changed.general.language = "cs".into();
        let mut json = serde_json::to_value(&changed).unwrap();
        assert_eq!(Settings::from_saved(&json.to_string()), changed);
        json["downloads"]["conflict"] = "from the future".into();
        json["appearance"] = 7.into();
        let read = Settings::from_saved(&json.to_string());
        assert_eq!(read, changed);
        assert_eq!(Settings::from_saved("{not json"), Settings::default());
    }

    #[test]
    fn start_minimized_and_autostart_keep_the_window_closed() {
        let mut general = General::default();
        assert!(general.starts_with_main_window(false));
        assert!(!general.starts_with_main_window(true));
        // A hidden tray icon is no reason to bring the window up at start.
        general.hide_tray_icon = true;
        assert!(general.starts_with_main_window(false));
        assert!(!general.starts_with_main_window(true));
        general.start_minimized = true;
        assert!(!general.starts_with_main_window(false));
        assert!(!general.starts_with_main_window(true));
    }

    #[test]
    fn secondary_download_action_round_trips_through_settings_patches() {
        use serde_json::json;

        let mut settings = Settings::default();
        for (wire, expected) in [
            (
                json!({"type": "queue", "queueId": "main"}),
                SecondaryDownloadAction::Queue {
                    queue_id: "main".into(),
                },
            ),
            (
                json!({"type": "queue", "queueId": "custom-id"}),
                SecondaryDownloadAction::Queue {
                    queue_id: "custom-id".into(),
                },
            ),
            (
                json!({"type": "queuePicker"}),
                SecondaryDownloadAction::QueuePicker,
            ),
            (
                json!({"type": "queue", "queueId": "custom-id"}),
                SecondaryDownloadAction::Queue {
                    queue_id: "custom-id".into(),
                },
            ),
            (json!({"type": "later"}), SecondaryDownloadAction::Later),
        ] {
            settings
                .apply_patch(&json!({"downloads": {"secondaryAction": wire}}))
                .unwrap();
            assert_eq!(settings.downloads.secondary_action, expected);
            let serialized = serde_json::to_value(&settings).unwrap();
            assert_eq!(serialized["downloads"]["secondaryAction"], wire);
            assert_eq!(
                serde_json::from_value::<Settings>(serialized).unwrap(),
                settings
            );
        }
    }

    #[test]
    fn patch_merges_nested_values() {
        let mut s = Settings::default();
        s.apply_patch(&serde_json::json!({"appearance": {"theme": "light"}, "downloads": {"speedLimiterEnabled": true}}))
            .unwrap();
        assert_eq!(s.appearance.theme, Theme::Light);
        assert!(s.downloads.speed_limiter_enabled);
        assert_eq!(s.appearance.accent, "prism");
    }

    #[test]
    fn interface_size_defaults_and_stays_in_range() {
        // Settings saved before 1.2.17 open at 100 %; a hand-edited value can't make it unusable.
        let mut s: Settings = serde_json::from_str(r#"{"appearance":{"theme":"dark"}}"#).unwrap();
        assert_eq!(s.appearance.ui_scale, 100);
        assert_eq!(s.appearance.ui_zoom(), 1.0);
        s.apply_patch(&serde_json::json!({"appearance": {"uiScale": 125}}))
            .unwrap();
        assert_eq!(s.appearance.ui_zoom(), 1.25);
        s.appearance.ui_scale = 10;
        assert_eq!(s.appearance.ui_zoom(), 0.8);
        s.appearance.ui_scale = 900;
        assert_eq!(s.appearance.ui_zoom(), 2.0);
    }

    #[test]
    fn quick_limits_and_subtitle_files_keep_their_values() {
        // Settings saved before 1.2.13 get the three quick limits and SRT files.
        let mut s: Settings =
            serde_json::from_str(r#"{"downloads":{"speedLimit":1048576}}"#).unwrap();
        assert_eq!(s.downloads.speed_presets, [10 << 20, 2 << 20, 256 << 10]);
        assert_eq!(s.video.subtitle_format, "srt");
        s.apply_patch(&serde_json::json!({
            "downloads": {"speedPresets": [5_000_000, 1_000_000, 100_000]},
            "video": {"subtitleFormat": "original"}
        }))
        .unwrap();
        assert_eq!(s.downloads.speed_presets, [5_000_000, 1_000_000, 100_000]);
        assert_eq!(s.downloads.speed_limit, 1 << 20);
        assert_eq!(s.video.subtitle_format, "original");
    }

    #[test]
    fn only_tracker_addresses_become_extra_trackers() {
        let mut s = Settings::default();
        assert!(s.connection.extra_trackers().is_empty());
        s.apply_patch(&serde_json::json!({"connection": {"torrentTrackers": [
            " udp://tracker.example.org:1337/announce ",
            "https://t.example/announce",
            "udp://tracker.example.org:1337/announce",
            "wss://tracker.example/ws",
            "tracker.example.org:80",
            "ftp://x.example/a",
            "file:///etc/passwd",
            "",
        ]}}))
        .unwrap();
        assert_eq!(
            s.connection.extra_trackers(),
            [
                "udp://tracker.example.org:1337/announce",
                "https://t.example/announce",
                "wss://tracker.example/ws",
            ]
        );
    }

    #[test]
    fn own_sound_files_play_only_where_chosen() {
        // #67: and the app reads no file but those.
        let s = Sounds {
            complete_sound: "custom".into(),
            custom_complete: "/s/done.mp3".into(),
            custom_queue: "/s/q.ogg".into(),
            ..Default::default()
        };
        assert_eq!(s.custom_file("complete", "custom"), Some("/s/done.mp3"));
        assert_eq!(s.custom_file("complete", "kalimba"), None);
        assert_eq!(s.custom_file("failed", "custom"), None);
        assert_eq!(s.custom_file("queue", "classic"), Some("/s/q.ogg"));
        assert!(s.is_custom_file("/s/q.ogg"));
        assert!(!s.is_custom_file("/etc/passwd"));
        assert!(!s.is_custom_file(""));
        // Settings saved by an older version keep Prism's sounds.
        let old: Sounds = serde_json::from_str(r#"{"completeSound":"kalimba"}"#).unwrap();
        assert_eq!(old.custom_file("complete", &old.complete_sound), None);
    }

    #[test]
    fn open_when_finished_never_opens_programs() {
        let mut d = Downloads::default();
        // Off until turned on, PDF listed.
        assert!(!d.opens_type("a.pdf"));
        d.open_when_finished = true;
        assert!(d.opens_type("Report.PDF"));
        assert!(d.opens_type("dir/Report.pdf"));
        assert!(!d.opens_type("song.mp3"));
        d.open_types = vec!["exe".into(), ".MP3".into(), " ".into(), "sh".into()];
        assert!(d.opens_type("song.mp3"));
        // Listed, yet never opened.
        assert!(!d.opens_type("setup.exe"));
        assert!(!d.opens_type("install.sh"));
        for name in [
            "a.exe",
            "a.BAT",
            "a.cmd",
            "a.ps1",
            "a.vbs",
            "a.js",
            "a.jar",
            "x.lnk",
            "x.url",
            "x.reg",
            "x.app",
            "x.dmg",
            "x.pkg",
            "x.deb",
            "x.AppImage",
            "x.apk",
            "x.desktop",
            "x.msi",
            "x.scr",
            "x.hta",
            "README",
            "noext.",
            "a.pdf.exe",
            ".bashrc",
            "a.exe. ",
        ] {
            assert!(never_opens(name), "{name}");
        }
        assert!(!never_opens("a.exe.pdf"));
        assert!(!never_opens("movie.mkv"));
    }

    #[test]
    fn archive_and_open_settings_load_from_older_documents() {
        let old: Settings = serde_json::from_str(r#"{"downloads":{"autoStart":false}}"#).unwrap();
        assert!(!old.downloads.open_when_finished);
        assert_eq!(old.downloads.open_types, ["pdf"]);
        assert_eq!(old.archives, ArchiveSettings::default());
        assert!(!old.archives.auto_extract && !old.archives.delete_after);
        let mut s = Settings::default();
        s.apply_patch(&serde_json::json!({
            "archives": {"autoExtract": true, "passwords": ["one", "two"]},
            "downloads": {"openWhenFinished": true, "openTypes": ["pdf", "mp4"]}
        }))
        .unwrap();
        assert!(s.archives.auto_extract && !s.archives.delete_after);
        assert_eq!(s.archives.passwords, ["one", "two"]);
        assert!(s.downloads.opens_type("clip.mp4"));
        let wire = serde_json::to_value(&s).unwrap();
        assert_eq!(wire["archives"]["autoExtract"], true);
        assert_eq!(wire["archives"]["deleteAfter"], false);
        assert_eq!(wire["downloads"]["openTypes"][1], "mp4");
    }

    #[test]
    fn calendar_setting_defaults_and_patches() {
        let mut s = Settings::default();
        assert_eq!(s.general.calendar, Calendar::Jalali);
        s.apply_patch(&serde_json::json!({"general": {"calendar": "gregorian"}}))
            .unwrap();
        assert_eq!(s.general.calendar, Calendar::Gregorian);
        // Older settings without `calendar` deserialize cleanly to the default.
        let old: General = serde_json::from_str(r#"{"language":"fa"}"#).unwrap();
        assert_eq!(old.calendar, Calendar::Jalali);
    }

    #[test]
    fn lightweight_mode_is_off_until_turned_on() {
        // Settings from before it (#396) load with it off.
        let old: Settings =
            serde_json::from_str(r#"{"appearance":{"theme":"dark","windowMaterial":true}}"#)
                .unwrap();
        assert!(!old.appearance.lightweight);
        assert!(!old.appearance.software_rendering);
        assert!(old.appearance.window_material);
        let mut s = Settings::default();
        assert!(!s.appearance.lightweight);
        s.apply_patch(&serde_json::json!({"appearance": {"lightweight": true}}))
            .unwrap();
        assert!(s.appearance.lightweight);
        // The settings it overrides keep their own values for when it's off again.
        assert!(s.appearance.window_material);
        assert!(!s.appearance.material());
        s.appearance.lightweight = false;
        assert!(s.appearance.material());
    }
}
