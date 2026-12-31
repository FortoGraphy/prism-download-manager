// Types mirroring prism-core (serde camelCase). Keep in sync with
// crates/prism-core/src/{model,settings,events}.rs.

export type ItemKind = "http" | "ftp" | "hls" | "dash" | "video" | "torrent" | "received";
export type Status =
  | "idle"
  | "queued"
  | "connecting"
  | "downloading"
  | "retrying"
  | "paused"
  | "processing"
  | "completed"
  | "failed";

export interface MediaInfo {
  title?: string | null;
  thumbnail?: string | null;
  duration?: number | null;
  quality?: string | null;
  site?: string | null;
  pageUrl?: string | null;
  /** 1-based position in the playlist it was picked from. */
  playlistIndex?: number | null;
  /** Only this part of the video is downloaded. */
  section?: VideoSection | null;
}

/** A part of a video, in seconds from its start (`prism_video::Section`). */
export interface VideoSection {
  start: number;
  end: number;
}

export interface DownloadItem {
  id: string;
  kind: ItemKind;
  url: string;
  finalUrl?: string | null;
  fileName: string;
  saveDir: string;
  size?: number | null;
  downloaded: number;
  status: Status;
  error?: string | null;
  category: string;
  queueId?: string | null;
  description: string;
  referer?: string | null;
  addedAt: number;
  lastTryAt?: number | null;
  finishedAt?: number | null;
  resumable?: boolean | null;
  connections: number;
  speedLimit: number;
  checksum?: string | null;
  trashed: boolean;
  /** Kept in the list: Remove completed leaves it (#217). */
  pinned?: boolean;
  position: number;
  mirrors: string[];
  grabberProject?: string | null;
  media?: MediaInfo | null;
  /** How it was fetched; also what became of its archive (`archive`, #339) and the download
   * window's "Open when finished" (`openWhenFinished`, #391). */
  request?: { archive?: ArchiveNote; openWhenFinished?: boolean } | null;
}

/** What became of a finished archive's extraction (Settings › Downloads › Archives, #339). */
export interface ArchiveNote {
  state: "extracting" | "extracted" | "needsPassword" | "waiting" | "failed";
  /** The folder the files went into. */
  folder?: string;
  /** Why it failed or waits: "missingParts", "damaged", "noSpace", "tooBig", "unsupported", "io", "interrupted". */
  reason?: string;
  /** The error, or the parts still missing (English). */
  detail?: string;
  /** Entries left out (links, paths outside the folder). */
  skipped?: number;
  /** The archive was deleted after extracting. */
  deleted?: boolean;
}

/** What "Extract" answers: the folder, or why not (`reason` as in ArchiveNote, or "needsPassword" / "busy"). */
export interface ExtractOutcome {
  folder?: string | null;
  reason?: string | null;
  detail?: string | null;
  skipped: number;
}

export interface Progress {
  id: string;
  status: Status;
  downloaded: number;
  size?: number | null;
  speed: number;
  etaSecs?: number | null;
  connections: number;
  detail?: string | null;
  /** Share done (0–1) while the size isn't known (a part of a video being cut). */
  fraction?: number | null;
}

export interface SegmentInfo {
  start: number;
  pos: number;
  end: number;
  speed: number;
  state: string;
}

export interface ItemDetails {
  item: DownloadItem;
  segments: SegmentInfo[];
  progress?: Progress | null;
  speedHistory: number[];
  /** A running torrent's pieces and peers (it has no segments). */
  torrent?: TorrentDetails | null;
}

export interface TorrentPieces {
  total: number;
  done: number;
  /** Bytes per piece. */
  pieceSize?: number;
  /** The pieces in equal runs, in order: the share (0..1) of each run downloaded. */
  map: number[];
}

export interface PeerInfo {
  address: string;
  client?: string | null;
  downloaded: number;
  speed: number;
}

export type TorrentPriority = "high" | "normal" | "low" | "skip";

export interface TorrentContentFile {
  index: number;
  path: string;
  size: number;
  /** Null while it isn't known (the data on disk is being checked). */
  downloaded: number | null;
  priority: TorrentPriority;
}

/** A torrent's files and pieces, for the tabs of the details pane. */
export interface TorrentContents {
  /** Empty until the torrent's metadata is in. */
  files: TorrentContentFile[];
  /** Null when the torrent is finished, or its data still being checked. */
  pieces: TorrentPieces | null;
}

export interface TorrentDetails {
  pieces?: TorrentPieces | null;
  peers: PeerInfo[];
  /** Peers the torrent knows of, connected or not (shown in brackets, like other clients). */
  known?: number;
}

export interface Category {
  id: string;
  name: string;
  icon: string;
  extensions: string[];
  saveDir?: string | null;
  builtin: boolean;
  position: number;
}

export type PostAction =
  | { type: "none" }
  | { type: "exit" }
  | { type: "sleep" }
  | { type: "hibernate" }
  | { type: "shutdown" }
  | { type: "lock" }
  | { type: "sound" }
  | { type: "command"; value: string };

export interface Schedule {
  enabled: boolean;
  startTime?: string | null;
  stopTime?: string | null;
  days: number[];
  onceDate?: string | null;
  retryFailed: boolean;
  onComplete: PostAction;
  wake: boolean;
}

export interface Queue {
  id: string;
  name: string;
  maxConcurrent: number;
  speedLimit: number;
  position: number;
  builtin: boolean;
  schedule: Schedule;
  running: boolean;
}

export interface GrabberProject {
  id: string;
  name: string;
  config: GrabberConfig;
  results: { files?: FoundFile[]; pages?: number; running?: boolean };
  createdAt: number;
  updatedAt: number;
}

export type GrabberScope = "sameHost" | "sameDomain" | "subPath" | "any";

export interface GrabberConfig {
  startUrl: string;
  depth: number;
  scope: GrabberScope;
  extensions: string[];
  includeEmbedded: boolean;
  filesAnyHost: boolean;
  maxPages: number;
  concurrency: number;
  exclude: string[];
  fetchSizes: boolean;
  login?: { username: string; password: string; formUrl?: string | null; formFields: [string, string][] } | null;
  userAgent: string;
  cookies: string;
}

export interface FoundFile {
  url: string;
  fileName: string;
  size?: number | null;
  mime?: string | null;
  referer: string;
  depth: number;
}

export type GrabberEvent =
  | { type: "pageVisited"; url: string; depth: number; pages: number; queued: number }
  | { type: "fileFound"; file: FoundFile }
  | { type: "pageError"; url: string; error: string }
  | { type: "finished"; pages: number; files: number; cancelled: boolean };

export type Theme = "system" | "dark" | "light";
export type ConflictAction = "ask" | "rename" | "overwrite";
export type Calendar = "jalali" | "gregorian";

export interface Settings {
  general: {
    launchAtStartup: boolean;
    startMinimized: boolean;
    closeToTray: boolean;
    /** No icon in the notification area; starting Prism again brings the window back. */
    hideTrayIcon: boolean;
    showCaptureDialog: boolean;
    skipDialogForCategorized: boolean;
    showProgressWindow: boolean;
    progressWindowInBackgroundOnly: boolean;
    showCompletionDialog: boolean;
    completionWindowInBackgroundOnly: boolean;
    /** Not for downloads in a queue (#479). */
    noCompletionWindowForQueues?: boolean;
    notifications: boolean;
    confirmDelete: boolean;
    useTrash: boolean;
    checkUpdates: boolean;
    /** UI language code ("en", "cs", …); "" = the system's language. */
    language: string;
    /** Calendar used for dates and date pickers when the UI language is Persian. */
    calendar?: Calendar;
    /** Finished downloads whose file was deleted from the computer leave the list. */
    removeDeletedFiles: boolean;
    /** Finished downloads leave the list after this many days (0 = never, #224). */
    removeFinishedAfterDays?: number;
    /** They leave the list a few seconds after they finish (#492). */
    removeFinishedAtOnce?: boolean;
    /** macOS: no Dock icon while Prism waits in the menu bar. */
    hideDockIcon: boolean;
  };
  appearance: {
    theme: Theme;
    /** A preset's name, or "custom" for `customAccent`. */
    accent: string;
    /** The colour picked for the custom accent (`#rrggbb`). */
    customAccent?: string;
    /** Colours kept in the accent picker, newest first. */
    savedColors?: string[];
    density: "comfortable" | "compact";
    motion: "system" | "full" | "reduced";
    reduceTransparency: boolean;
    windowMaterial: boolean;
    /** The system's title bar and frame instead of Prism's (#236). */
    systemTitleBar?: boolean;
    /** Lightweight mode (#396): no glass, window material, shadows or animations, for older
     *  graphics cards and slow PCs. Missing in settings from before 1.4.0. */
    lightweight?: boolean;
    /** The windows are drawn without the graphics card (#566, #568); needs a restart. */
    softwareRendering?: boolean;
    visibleColumns: string[];
    /** Just the download list: no sidebar, details pane or tips. */
    compactView: boolean;
    showCategories: boolean;
    /** The list Prism opens on (#213). */
    startView?: "all" | "unfinished";
    /** Toolbar buttons hidden in Settings › Appearance (ids from `TOOLBAR_TOOLS`). */
    hiddenTools?: string[];
    /** Sidebar sections hidden in Settings › Appearance (ids from `SIDEBAR_SECTIONS`). */
    hiddenSidebar?: string[];
    /** Interface size in percent (#86), see `lib/zoom.ts`. */
    uiScale?: number;
    /** The name of an installed font for the interface (#475); empty is Prism's own. */
    uiFont?: string;
  };
  downloads: {
    secondaryAction: SecondaryDownloadAction;
    defaultDir: string;
    useCategoryFolders: boolean;
    defaultConnections: number;
    maxConnections: number;
    conflict: ConflictAction;
    maxRetries: number;
    maxSimultaneous: number;
    speedLimit: number;
    speedLimiterEnabled: boolean;
    /** Prism starts with the limiter off (#478). */
    limiterOffOnStart?: boolean;
    /** Limits offered by the status bar's Limit menu, fastest first. */
    speedPresets?: number[];
    /** Start again what was running when Prism closed (#213). */
    continueOnStart?: boolean;
    /** Folders downloads were saved to lately, newest first (#212). */
    recentDirs?: string[];
    verifyChecksums: boolean;
    autoStart: boolean;
    useServerTimestamp: boolean;
    /** Windows' Mark of the Web on finished files (#348). */
    markOfTheWeb: boolean;
    /** Open a finished file of a type in `openTypes` with its app (#391). */
    openWhenFinished: boolean;
    /** Extensions without dots ("pdf"). Programs and scripts never open (lib/openTypes.ts). */
    openTypes: string[];
  };
  /** Extracting finished archives (#339, #345). */
  archives: {
    autoExtract: boolean;
    /** Delete the archive once every file in it was extracted. */
    deleteAfter: boolean;
    /** Tried in this order for encrypted archives. */
    passwords: string[];
  };
  connection: {
    userAgent: string;
    connectTimeoutSecs: number;
    readTimeoutSecs: number;
    httpVersion: "http1" | "auto" | "http3";
    maxConnectionsPerHost: number;
    /** Trackers added to every torrent next to its own (#175). */
    torrentTrackers?: string[];
    torrentPort?: number;
    torrentFolder?: string;
    torrentWatch?: string;
    /** Torrents save their files without a folder of their own (#487). */
    torrentNoFolder?: boolean;
  };
  proxy: {
    mode: "none" | "system" | "http" | "socks5";
    address: string;
    username: string;
    password: string;
    bypass: string[];
    /** Only the sites in `onlyFor` use the proxy (#486). */
    onlyListed?: boolean;
    onlyFor?: string[];
    /** A SOCKS5 proxy carries the torrents' peer connections too (#363). */
    torrents: boolean;
  };
  capture: {
    enabled: boolean;
    extensions: string[];
    mimeTypes: string[];
    excludedSites: string[];
    /** The sites whose cookies and sign-in headers come along from the browser (#268). */
    browserSession?: "all" | "sites" | "off";
    sessionSites?: string[];
    minSizeKb: number;
    bypassKey: "alt" | "ctrl" | "shift" | "none";
    /** Invert the key (#191): the browser keeps every download unless the key is held while clicking. */
    holdToCapture: boolean;
    videoButton: boolean;
    /** The extension's button on videos: the "Download" pill or a small round Prism icon (#215). */
    videoButtonStyle?: "full" | "compact";
    videoMinDurationSecs: number;
  };
  sounds: {
    enabled: boolean;
    onComplete: boolean;
    onFailed: boolean;
    onQueueDone: boolean;
    /** When a download is added to the list (#443). */
    onAdded?: boolean;
    volume: number;
    /** "classic", a built-in complete-<id>, or "custom" for customComplete. */
    completeSound: string;
    /** Sound files of one's own ("" = Prism's sound). */
    customComplete: string;
    customFailed: string;
    customQueue: string;
    customAdded?: string;
  };
  clipboard: { monitor: boolean; ask: boolean };
  /** AI agents (MCP) and scripts may control Prism (#232); missing in settings from before 1.3.0. */
  automation?: { enabled: boolean };
  /** Notes from Prism's authors (1.4.0); missing in settings from before. */
  announcements?: { enabled: boolean; seen: string[] };
  /** Prism Send (1.4.0): files and text to nearby devices; missing in settings from before. */
  send?: { alias: string; folder: string; addToList: boolean; favourites: { fingerprint: string; alias: string }[]; pin: string; fast: boolean };
  /** Sites left out of the statistics, with their subdomains (PR #380); missing in settings from
   *  before 1.4.0, so read it with `?? []`. */
  hiddenStatisticsSites?: string[];
  grabber: { defaultDepth: number; maxPages: number; concurrentRequests: number; respectRobots: boolean };
  antivirus: {
    enabled: boolean;
    kind: "auto" | "defender" | "clamav" | "custom";
    command: string;
    args: string;
    extensions: string[];
  };
  video: {
    ytdlpPath: string;
    ffmpegPath: string;
    autoUpdate: boolean;
    preferredHeight: number;
    /** "av1", "vp9", "h264", or "" for Prism's usual order (#152). */
    preferredCodec?: string;
    container: string;
    /** Finished .ts and .mkv files become .mp4, without encoding again (#437). */
    remuxToMp4?: boolean;
    removeAfterRemux?: boolean;
    audioFormat: string;
    embedSubtitles: boolean;
    /** Also keep the subtitles as files next to the video (#108). */
    writeSubtitles?: boolean;
    subtitleFormat?: "srt" | "original";
    subtitleLangs: string;
    /** Machine-made subtitles when a video has none in those languages (#257). */
    autoSubtitles?: boolean;
    embedThumbnail: boolean;
    embedMetadata: boolean;
    embedChapters: boolean;
    sponsorblock: "off" | "mark" | "remove";
    accelerate: boolean;
    cookiesFromBrowser: string;
    fileTemplate: string;
    /** Start playlist videos' file names with their position ("01 - Title"). */
    numberPlaylistVideos: boolean;
    /** A playlist's videos in a folder named after it (#375). */
    playlistFolder?: boolean;
  };
  /** Models from Hugging Face. */
  huggingFace: {
    /** "" = HF_ENDPOINT if set, else huggingface.co; or a mirror's address. */
    endpoint: string;
    /** For gated and private models ("" = the one the Hugging Face tools saved, if any). */
    token: string;
    /** "" = Models in the download folder. */
    folder: string;
  };
  shortcuts: Record<string, string>;
  onboardingDone: boolean;
  /** The app version whose "What's new" was shown ("" before 1.1.0). */
  lastSeenVersion: string;
}

export type CaptureSource = "manual" | "browser" | "clipboard" | "batch" | "grabber";

export interface CaptureInfo {
  id: string;
  source: CaptureSource;
  kind: ItemKind;
  url: string;
  finalUrl?: string | null;
  fileName: string;
  size?: number | null;
  mime?: string | null;
  resumable?: boolean | null;
  category: string;
  saveDir: string;
  referer?: string | null;
  pageUrl?: string | null;
  description: string;
  probing: boolean;
  probeError?: string | null;
  exists: boolean;
  needsAuth: boolean;
  /** A download of the same address already in the list (#221). */
  already?: string | null;
}

/** A file in the ZIP a Download File window is about to download ("What’s inside"). */
export interface ZipFile {
  /** Its number in the archive (what `extractZipFile` takes). */
  index: number;
  /** Path inside the archive, folders separated by `/`. */
  path: string;
  /** Unpacked size. */
  size: number;
  encrypted: boolean;
  /** Prism can download just this file (stored or deflated, not encrypted). */
  extractable: boolean;
}

export interface BatchEntry {
  url: string;
  fileName: string;
  size?: number | null;
  mime?: string | null;
  category: string;
  referer?: string | null;
  text?: string | null;
}

export interface BatchInfo {
  id: string;
  title: string;
  pageUrl?: string | null;
  entries: BatchEntry[];
}

export interface SniffedStream {
  url: string;
  kind: string;
  mime?: string | null;
  size?: number | null;
  label?: string | null;
}

export interface VideoCapture {
  id: string;
  pageUrl: string;
  title?: string | null;
  streams: SniffedStream[];
  preselected?: string | null;
}

export type StartMode = { type: "now" } | { type: "later" } | { type: "queue"; queueId: string };
export type SecondaryDownloadAction = Exclude<StartMode, { type: "now" }> | { type: "queuePicker" };

/** Files and bytes of one day (`2026-12-02`), site or category (stats.rs). */
export interface StatTotal {
  key: string;
  files: number;
  bytes: number;
}

/** Settings › Statistics: days oldest first, the top sites and every category most first. */
export interface Statistics {
  days: StatTotal[];
  hosts: StatTotal[];
  categories: StatTotal[];
  total: StatTotal;
}

export interface Bootstrap {
  version: string;
  items: DownloadItem[];
  categories: Category[];
  queues: Queue[];
  settings: Settings;
  grabberProjects: GrabberProject[];
  dataDir: string;
  captures: CaptureInfo[];
}

export type CoreEvent =
  | { type: "itemsAdded"; payload: DownloadItem[] }
  | { type: "itemUpdated"; payload: DownloadItem }
  | { type: "itemsRemoved"; payload: string[] }
  | { type: "progress"; payload: Progress[] }
  | { type: "queuesChanged"; payload: Queue[] }
  | { type: "categoriesChanged"; payload: Category[] }
  | { type: "settingsChanged"; payload: Settings }
  | { type: "captureRequested"; payload: CaptureInfo }
  | { type: "captureUpdated"; payload: CaptureInfo }
  | { type: "zipProgress"; payload: { captureId: string; index: number; done: number; total: number } }
  | { type: "batchRequested"; payload: BatchInfo }
  | { type: "videoRequested"; payload: VideoCapture }
  | { type: "completed"; payload: DownloadItem }
  | { type: "failed"; payload: DownloadItem }
  | { type: "queueFinished"; payload: { queue_id: string; name: string } }
  | { type: "whenDoneChanged"; payload: PostAction }
  | { type: "postActionPending"; payload: { action: PostAction; seconds: number } }
  | { type: "playSound"; payload: { kind: string } }
  | { type: "notify"; payload: { title: string; body: string } }
  | { type: "clipboardUrls"; payload: string[] }
  | { type: "grabber"; payload: { project_id: string; event: GrabberEvent } }
  | { type: "toolsProgress"; payload: { tool: string; downloaded: number; total?: number | null } }
  | { type: "mediaJob"; payload: import("./media").MediaJob }
  | { type: "showMain" }
  | { type: "exitRequested" };
