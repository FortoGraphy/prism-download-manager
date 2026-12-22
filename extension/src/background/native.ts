import { api } from '../shared/api';
import { Correlator, NativeError, classifyDisconnect } from '../shared/correlator';
import type { TransportKind } from '../shared/messages';
import type { AppRequest, ReplyMap } from '../shared/protocol';
import { NATIVE_HOST_NAME } from '../shared/protocol';
import {
  BRIDGE_KEY,
  BridgeClient,
  type BridgeConfig,
  loadBridgeConfig,
  normalizeBridgeConfig,
} from './bridge';

type AnyReply = { id?: string | number; ok?: boolean; error?: { code?: string; message?: string } } & Record<string, unknown>;

export interface RequestOptions {
  timeoutMs?: number;
  /** Ask the host not to launch the app when it isn't running. */
  noLaunch?: boolean;
}

type Listener = (ok: boolean, err?: NativeError, reply?: AnyReply, transport?: TransportKind) => void;

/**
 * Long-lived native messaging port with request/response correlation and automatic fallback
 * to the Linux Local Bridge when native messaging is unavailable (`host_missing`/`host_forbidden`)
 * and a pairing config is stored.
 *
 * - Always prefers native messaging first so migrating from Snap/Flatpak to `.deb`/`.rpm`
 *   upgrades seamlessly.
 * - Keeps the native port open (which also keeps the Chrome MV3 service worker alive).
 * - Falls back to one-shot `sendNativeMessage` when the native port dies mid-request.
 */
export class NativeClient {
  private port: chrome.runtime.Port | null = null;
  private readonly corr = new Correlator<AnyReply>(3000);
  private hostMissingUntil = 0;
  private lastMissingError: NativeError | null = null;
  private listeners: Listener[] = [];
  private bridgeConfig: BridgeConfig | null = null;
  private bridgeLoaded = false;
  private activeTransport: TransportKind | null = null;

  constructor(
    private readonly hostName = NATIVE_HOST_NAME,
    private readonly bridge = new BridgeClient(),
  ) {
    api.storage?.onChanged?.addListener((changes, area) => {
      if (area === 'local' && changes[BRIDGE_KEY]) {
        this.bridgeConfig = normalizeBridgeConfig(changes[BRIDGE_KEY].newValue);
        this.bridgeLoaded = true;
      }
    });
  }

  /** Observes every completed request (used for the connection indicator). */
  onResult(l: Listener): void {
    this.listeners.push(l);
  }

  get connected(): boolean {
    return this.port !== null || (this.activeTransport === 'bridge' && this.bridgeConfig !== null);
  }

  get transport(): TransportKind | null {
    return this.activeTransport;
  }

  getBridgeConfig(): BridgeConfig | null {
    return this.bridgeConfig;
  }

  setBridgeConfig(cfg: BridgeConfig | null): void {
    this.bridgeConfig = cfg;
    this.bridgeLoaded = true;
    if (!cfg && this.activeTransport === 'bridge') this.activeTransport = null;
  }

  async initBridge(): Promise<BridgeConfig | null> {
    if (!this.bridgeLoaded) {
      this.bridgeConfig = await loadBridgeConfig();
      this.bridgeLoaded = true;
    }
    return this.bridgeConfig;
  }

  /** Clears native-host missing backoff so the next request probes native first again. */
  probeNativeNow(): void {
    this.hostMissingUntil = 0;
    this.lastMissingError = null;
  }

  /** Tests a candidate bridge config directly without altering native state. */
  async testBridge<K extends AppRequest['type']>(
    cfg: BridgeConfig,
    msg: Extract<AppRequest, { type: K }>,
    timeoutMs = 4000,
  ): Promise<ReplyMap[K]> {
    const id = this.corr.nextId();
    const reply = await this.bridge.send(cfg, { ...msg, id, noLaunch: true }, timeoutMs);
    if (reply.ok === false) {
      throw new NativeError(reply.error?.code ?? 'app_error', reply.error?.message ?? 'request failed');
    }
    return reply as unknown as ReplyMap[K];
  }

  private emit(ok: boolean, err?: NativeError, reply?: AnyReply, transport?: TransportKind): void {
    for (const l of this.listeners) {
      try {
        l(ok, err, reply, transport);
      } catch {
        /* ignore */
      }
    }
  }

  private connect(): chrome.runtime.Port {
    if (this.port) return this.port;
    const port = api.runtime.connectNative(this.hostName);
    this.port = port;
    port.onMessage.addListener((msg: AnyReply) => {
      if (!this.corr.resolve(msg)) console.debug('[prism] unmatched native reply', msg);
    });
    port.onDisconnect.addListener((p: chrome.runtime.Port & { error?: { message?: string } }) => {
      const message = p.error?.message ?? api.runtime.lastError?.message ?? 'native host disconnected';
      const code = classifyDisconnect(message);
      if (this.port === port) this.port = null;
      if (code === 'host_missing' || code === 'host_forbidden') {
        this.hostMissingUntil = Date.now() + 5000;
        this.lastMissingError = new NativeError(code, message);
      }
      this.corr.rejectAll(new NativeError(code, message));
    });
    return port;
  }

  /** Closes the port (the host exits on EOF). */
  disconnect(): void {
    const p = this.port;
    this.port = null;
    try {
      p?.disconnect();
    } catch {
      /* ignore */
    }
    this.corr.rejectAll(new NativeError('disconnected', 'port closed'));
  }

  async request<K extends AppRequest['type']>(
    msg: Extract<AppRequest, { type: K }>,
    opts: RequestOptions = {},
  ): Promise<ReplyMap[K]> {
    const timeoutMs = opts.timeoutMs ?? 3000;
    const id = this.corr.nextId();
    const envelope = { ...msg, id, ...(opts.noLaunch ? { noLaunch: true } : {}) };
    const cfg = await this.initBridge();
    let usedTransport: TransportKind = 'native';
    try {
      let reply: AnyReply;
      const nativeBackedOff = Date.now() < this.hostMissingUntil && this.lastMissingError !== null;
      if (nativeBackedOff) {
        if (!cfg) throw this.lastMissingError!;
        usedTransport = 'bridge';
        reply = await this.bridge.send(cfg, envelope, timeoutMs);
      } else {
        try {
          try {
            reply = await this.viaPort(id, envelope, timeoutMs);
          } catch (e) {
            const code = e instanceof NativeError ? e.code : 'disconnected';
            if (code !== 'host_exited' && code !== 'disconnected') throw e;
            // The port died under us: retry once as a one-shot message.
            reply = await this.viaOneShot(envelope, timeoutMs);
          }
        } catch (nativeErr) {
          const code = nativeErr instanceof NativeError ? nativeErr.code : 'error';
          if (
            (code === 'host_missing' || code === 'host_forbidden' || code === 'host_exited' || code === 'disconnected') &&
            cfg
          ) {
            usedTransport = 'bridge';
            reply = await this.bridge.send(cfg, envelope, timeoutMs);
          } else {
            throw nativeErr;
          }
        }
      }
      if (reply.ok === false) {
        throw new NativeError(reply.error?.code ?? 'app_error', reply.error?.message ?? 'request failed');
      }
      this.activeTransport = usedTransport;
      this.emit(true, undefined, reply, usedTransport);
      return reply as unknown as ReplyMap[K];
    } catch (e) {
      const err = e instanceof NativeError ? e : new NativeError('error', String((e as Error)?.message ?? e));
      this.emit(false, err, undefined, usedTransport);
      throw err;
    }
  }

  private viaPort(id: string, envelope: object, timeoutMs: number): Promise<AnyReply> {
    const port = this.connect();
    const wait = this.corr.wait(id, timeoutMs);
    try {
      port.postMessage(envelope);
    } catch (e) {
      if (this.port === port) this.port = null;
      this.corr.reject(id, new NativeError('disconnected', String((e as Error)?.message ?? e)));
    }
    return wait;
  }

  private async viaOneShot(envelope: object, timeoutMs: number): Promise<AnyReply> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<never>((_, rej) => {
      timer = setTimeout(() => rej(new NativeError('timeout', `no reply within ${timeoutMs} ms`)), timeoutMs);
    });
    try {
      const send = api.runtime.sendNativeMessage(this.hostName, envelope) as Promise<AnyReply>;
      return await Promise.race([send, timeout]);
    } catch (e) {
      if (e instanceof NativeError) throw e;
      const message = String((e as Error)?.message ?? e);
      throw new NativeError(classifyDisconnect(message), message);
    } finally {
      clearTimeout(timer);
    }
  }
}

export const native = new NativeClient();
