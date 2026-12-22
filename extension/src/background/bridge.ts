import { api } from '../shared/api';
import { NativeError } from '../shared/correlator';

export const BRIDGE_KEY = 'prism.bridge';

export interface BridgeConfig {
  port: number;
  /** 64 lowercase hex characters (256-bit secret). */
  token: string;
}

type AnyReply = { id?: string | number; ok?: boolean; error?: { code?: string; message?: string } } & Record<string, unknown>;

const CHALLENGE_HEADER = 'X-Prism-Challenge';
const PAIRING_RE = /^prism1:(\d{4,5}):([0-9a-fA-F]{64})$/;

/** Parses `prism1:<port>:<64-hex-token>` (trims whitespace). Returns `null` if malformed. */
export function parsePairingCode(raw: string): BridgeConfig | null {
  const m = PAIRING_RE.exec(raw.trim());
  if (!m) return null;
  const port = Number(m[1]);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) return null;
  return { port, token: m[2]!.toLowerCase() };
}

export function normalizeBridgeConfig(raw: unknown): BridgeConfig | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as { port?: unknown; token?: unknown };
  if (typeof r.port !== 'number' || !Number.isInteger(r.port) || r.port < 1024 || r.port > 65535) return null;
  if (typeof r.token !== 'string' || !/^[0-9a-fA-F]{64}$/.test(r.token)) return null;
  return { port: r.port, token: r.token.toLowerCase() };
}

export async function loadBridgeConfig(): Promise<BridgeConfig | null> {
  try {
    const r = await api.storage?.local?.get(BRIDGE_KEY);
    return normalizeBridgeConfig(r?.[BRIDGE_KEY]);
  } catch {
    return null;
  }
}

export async function saveBridgeConfig(config: BridgeConfig): Promise<void> {
  await api.storage?.local?.set({ [BRIDGE_KEY]: config });
}

export async function clearBridgeConfig(): Promise<void> {
  await api.storage?.local?.remove(BRIDGE_KEY);
}

function bytesToHex(bytes: Uint8Array): string {
  let out = '';
  for (let i = 0; i < bytes.length; i += 1) out += bytes[i]!.toString(16).padStart(2, '0');
  return out;
}

function constantTimeEq(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i += 1) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

/** HMAC-SHA256 over `prism-ipc-health-v1:<challenge>` keyed with the UTF-8 token, lowercase hex. */
export async function healthProof(token: string, challenge: string): Promise<string> {
  const enc = new TextEncoder();
  const key = await crypto.subtle.importKey('raw', enc.encode(token), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  const sig = await crypto.subtle.sign('HMAC', key, enc.encode(`prism-ipc-health-v1:${challenge}`));
  return bytesToHex(new Uint8Array(sig));
}

function randomChallenge(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return bytesToHex(bytes);
}

export class BridgeClient {
  constructor(private readonly fetchImpl: typeof fetch = (...args) => globalThis.fetch(...args)) {}

  /**
   * Verifies that the server listening on `127.0.0.1:<port>` actually holds `config.token`
   * before sending the Bearer token or browser cookies (GHSA-p4jr-mgjh-7vfr).
   */
  async verifyHealthProof(config: BridgeConfig, signal: AbortSignal): Promise<void> {
    const challenge = randomChallenge();
    const url = `http://127.0.0.1:${config.port}/v1/health`;
    let resp: Response;
    try {
      resp = await this.fetchImpl(url, {
        method: 'GET',
        headers: { [CHALLENGE_HEADER]: challenge },
        signal,
      });
    } catch (e) {
      if (signal.aborted) throw new NativeError('timeout', 'local bridge health check timed out');
      throw new NativeError('app_not_running', `Prism local bridge is not reachable (${String((e as Error)?.message ?? e)})`);
    }
    if (resp.status === 403) {
      throw new NativeError('host_forbidden', 'Prism local bridge rejected this extension origin');
    }
    if (!resp.ok) {
      throw new NativeError('app_not_running', `local bridge health returned HTTP ${resp.status}`);
    }
    let body: { ok?: unknown; app?: unknown; proof?: unknown };
    try {
      body = (await resp.json()) as { ok?: unknown; app?: unknown; proof?: unknown };
    } catch {
      throw new NativeError('unauthorized', 'local bridge health reply is not JSON');
    }
    const expected = await healthProof(config.token, challenge);
    const proven =
      body.ok === true &&
      body.app === 'prism' &&
      typeof body.proof === 'string' &&
      constantTimeEq(body.proof.toLowerCase(), expected);
    if (!proven) {
      throw new NativeError('unauthorized', 'local bridge failed Prism identity verification (check pairing code)');
    }
  }

  async send(config: BridgeConfig, envelope: object, timeoutMs: number): Promise<AnyReply> {
    const ac = new AbortController();
    const timer = setTimeout(() => ac.abort(), timeoutMs);
    try {
      await this.verifyHealthProof(config, ac.signal);
      const url = `http://127.0.0.1:${config.port}/v1/message`;
      let resp: Response;
      try {
        resp = await this.fetchImpl(url, {
          method: 'POST',
          headers: {
            Authorization: `Bearer ${config.token}`,
            'Content-Type': 'application/json',
          },
          body: JSON.stringify(envelope),
          signal: ac.signal,
        });
      } catch (e) {
        if (ac.signal.aborted) throw new NativeError('timeout', `no reply within ${timeoutMs} ms`);
        throw new NativeError('app_not_running', `Prism local bridge is not reachable (${String((e as Error)?.message ?? e)})`);
      }
      if (resp.status === 401 || resp.status === 403) {
        throw new NativeError('unauthorized', 'Prism local bridge rejected the pairing token');
      }
      let reply: AnyReply;
      try {
        reply = (await resp.json()) as AnyReply;
      } catch {
        throw new NativeError('bad_reply', `local bridge returned invalid JSON (HTTP ${resp.status})`);
      }
      if (!resp.ok && reply.ok === undefined) {
        throw new NativeError('app_error', `local bridge answered HTTP ${resp.status}`);
      }
      return reply;
    } finally {
      clearTimeout(timer);
    }
  }
}
