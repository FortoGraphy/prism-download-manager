/** Messages between content scripts / popup / options and the background (field `kind`). */
import type { DeclaredVideoCandidate } from './declared';
import type { ElementSource, MediaItem } from './media';
import type { BatchKind, VideoStream } from './protocol';
import type { StoredState } from './settings';
import type { SubtitleItem } from './subtitles';

export type ConnectionState = 'unknown' | 'connected' | 'app_down' | 'host_missing' | 'error';

export interface ConnectionInfo {
  state: ConnectionState;
  appVersion?: string;
  error?: string;
  errorCode?: string;
  checkedAt?: number;
}

export interface VideoOption {
  id: string;
  label: string;
  detail?: string;
  /** `element` = a source of the hovered <video> itself; `stream` = anything else sniffed in the tab. */
  group: 'element' | 'video' | 'audio' | 'stream';
  /** For app-resolved formats. */
  formatId?: string;
  /** For sniffed streams. */
  stream?: VideoStream;
  /** True when a sniffed manifest declares DRM protection. */
  drm?: boolean;
}

export interface VideoOptionsResult {
  source: 'probe' | 'sniffed';
  /** The page the app read the formats from (the hovered post on a feed); downloads use it. */
  pageUrl?: string;
  title?: string;
  options: VideoOption[];
  subtitles?: SubtitleItem[];
  notice?: string;
}

export type InternalMessage =
  | { kind: 'bypass'; url?: string; ts: number }
  | {
      kind: 'videoOptions';
      pageUrl: string;
      title: string;
      sources?: ElementSource[];
      postUrl?: string;
      declared?: DeclaredVideoCandidate[];
      subs?: SubtitleItem[];
      duration?: number;
      height?: number;
      isAudio?: boolean;
    }
  | { kind: 'videoDownload'; pageUrl: string; title: string; option: VideoOption }
  | { kind: 'downloadSubtitle'; pageUrl: string; title: string; subtitle: SubtitleItem }
  | { kind: 'popupState'; tabId: number }
  | { kind: 'refreshStatus' }
  | { kind: 'downloadMedia'; tabId: number; key: string }
  /** The popup's Clear: forget the media found on this tab so far (#234). */
  | { kind: 'clearMedia'; tabId: number }
  | { kind: 'collect'; tabId: number; mode: BatchKind; frameId?: number }
  | { kind: 'setPaused'; paused: boolean }
  | { kind: 'pauseSite'; host: string; paused: boolean }
  | { kind: 'setExtPrefs'; probeAllSites?: boolean; captureInlineMedia?: boolean; sendCookiesOnClick?: boolean }
  | { kind: 'openApp'; page?: 'main' | 'browserIntegration' | 'settings' }
  | { kind: 'syncSettings' }
  | { kind: 'saveSettings'; settings: unknown };

export interface PopupState {
  connection: ConnectionInfo;
  media: MediaItem[];
  subtitles?: SubtitleItem[];
  state: StoredState;
  tabUrl?: string;
  tabHost?: string;
}

export interface ActionResult {
  ok: boolean;
  error?: string;
  count?: number;
}
