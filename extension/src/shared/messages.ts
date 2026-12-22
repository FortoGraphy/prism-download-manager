/** Messages between content scripts / popup / options and the background (field `kind`). */
import type { ElementSource, MediaItem } from './media';
import type { BatchKind, BrowserName, VideoStream } from './protocol';
import type { StoredState } from './settings';

export type ConnectionState = 'unknown' | 'connected' | 'app_down' | 'host_missing' | 'error';
export type TransportKind = 'native' | 'bridge';

export interface ConnectionInfo {
  state: ConnectionState;
  transport?: TransportKind;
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
}

export interface VideoOptionsResult {
  source: 'probe' | 'sniffed';
  /** The page the app read the formats from (the hovered post on a feed); downloads use it. */
  pageUrl?: string;
  title?: string;
  options: VideoOption[];
  notice?: string;
}

export type InternalMessage =
  | { kind: 'bypass'; url?: string; ts: number }
  | { kind: 'videoOptions'; pageUrl: string; title: string; sources?: ElementSource[]; postUrl?: string }
  | { kind: 'videoDownload'; pageUrl: string; title: string; option: VideoOption }
  | { kind: 'popupState'; tabId: number }
  | { kind: 'refreshStatus' }
  | { kind: 'downloadMedia'; tabId: number; key: string }
  /** The popup's Clear: forget the media found on this tab so far (#234). */
  | { kind: 'clearMedia'; tabId: number }
  | { kind: 'collect'; tabId: number; mode: BatchKind; frameId?: number }
  | { kind: 'setPaused'; paused: boolean }
  | { kind: 'openApp'; page?: 'main' | 'browserIntegration' | 'settings' }
  | { kind: 'syncSettings' }
  | { kind: 'saveSettings'; settings: unknown }
  | { kind: 'reportBrowser'; browser: BrowserName }
  | { kind: 'saveBridge'; code: string }
  | { kind: 'clearBridge' }
  | { kind: 'bridgeStatus' };

export interface BridgeInfo {
  paired: boolean;
  port?: number;
  browser: BrowserName;
  connection: ConnectionInfo;
}

export interface PopupState {
  connection: ConnectionInfo;
  browser: BrowserName;
  bridgePaired: boolean;
  bridgePort?: number;
  media: MediaItem[];
  state: StoredState;
  tabUrl?: string;
}

export interface ActionResult {
  ok: boolean;
  error?: string;
  count?: number;
}
