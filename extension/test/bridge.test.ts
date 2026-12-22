import { beforeEach, describe, expect, it, vi } from 'vitest';

type Listener = (...a: unknown[]) => void;
const event = () => {
  const ls: Listener[] = [];
  return { addListener: (l: Listener) => ls.push(l), fire: (...a: unknown[]) => ls.forEach((l) => l(...a)) };
};

class FakePort {
  onMessage = event();
  onDisconnect = event();
  behavior: (m: Record<string, unknown>, p: FakePort) => void = (m, p) =>
    queueMicrotask(() => p.onMessage.fire({ id: m.id, ok: true, app: { version: '1.4.2' } }));
  postMessage(m: Record<string, unknown>) {
    this.behavior(m, this);
  }
  disconnect() {}
  die(message: string) {
    (this as unknown as { error: { message: string } }).error = { message };
    this.onDisconnect.fire(this);
  }
}

let nextBehavior: FakePort['behavior'] | null = null;
const chromeMock = {
  runtime: {
    lastError: undefined as undefined | { message: string },
    connectNative: vi.fn(() => {
      const p = new FakePort();
      if (nextBehavior) p.behavior = nextBehavior;
      return p;
    }),
    sendNativeMessage: vi.fn(),
  },
};
(globalThis as unknown as { chrome: unknown }).chrome = chromeMock;

const { BridgeClient, healthProof, parsePairingCode } = await import('../src/background/bridge');
const { NativeClient } = await import('../src/background/native');

const VALID_TOKEN = '0123456789abcdef'.repeat(4);

beforeEach(() => {
  nextBehavior = null;
  chromeMock.runtime.connectNative.mockClear();
  chromeMock.runtime.sendNativeMessage.mockClear();
});

describe('Local Bridge client & auto fallback', () => {
  it('parses and validates prism1:<port>:<token> pairing codes', () => {
    expect(parsePairingCode(`  prism1:47291:${VALID_TOKEN.toUpperCase()}  `)).toEqual({
      port: 47291,
      token: VALID_TOKEN,
    });
    expect(parsePairingCode('prism1:80:' + VALID_TOKEN)).toBeNull();
    expect(parsePairingCode('prism1:47291:short')).toBeNull();
    expect(parsePairingCode('bad:47291:' + VALID_TOKEN)).toBeNull();
  });

  it('matches Prism Rust health_proof HMAC-SHA256 vector', async () => {
    // Matches crates/prism-core/src/ipc.rs and crates/prism-native-host/src/ipc.rs
    expect(await healthProof('0123456789abcdef0123456789abcdef', '00ff')).toBe(
      '5676cfddd7e1b564e6a4853e0942105cf0290fa105d1ab6fa5b3c01efdc08b5a',
    );
  });

  it('refuses to send the Bearer token if /v1/health fails HMAC proof', async () => {
    const calls: Array<{ url: string; headers: Record<string, string> }> = [];
    const fakeFetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      calls.push({ url: String(input), headers: (init?.headers ?? {}) as Record<string, string> });
      return new Response(JSON.stringify({ ok: true, app: 'prism', proof: '00'.repeat(32) }), { status: 200 });
    });
    const client = new BridgeClient(fakeFetch as unknown as typeof fetch);
    await expect(client.send({ port: 47291, token: VALID_TOKEN }, { id: '1', type: 'status' }, 2000)).rejects.toMatchObject({
      code: 'unauthorized',
    });
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe('http://127.0.0.1:47291/v1/health');
    expect(calls[0]!.headers.Authorization).toBeUndefined();
  });

  it('falls back from missing native host to Local Bridge, then upgrades back to Native when available', async () => {
    const fakeFetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const headers = (init?.headers ?? {}) as Record<string, string>;
      if (url.endsWith('/v1/health')) {
        const challenge = headers['X-Prism-Challenge']!;
        const proof = await healthProof(VALID_TOKEN, challenge);
        return new Response(JSON.stringify({ ok: true, app: 'prism', proof }), { status: 200 });
      }
      expect(headers.Authorization).toBe(`Bearer ${VALID_TOKEN}`);
      return new Response(JSON.stringify({ id: '1', ok: true, app: { version: '1.4.2' }, captureEnabled: true }), {
        status: 200,
      });
    });

    const bridge = new BridgeClient(fakeFetch as unknown as typeof fetch);
    const client = new NativeClient('dev.prism.host', bridge);
    client.setBridgeConfig({ port: 47291, token: VALID_TOKEN });

    const seen: Array<{ ok: boolean; transport?: string }> = [];
    client.onResult((ok, _err, _reply, transport) => seen.push({ ok, transport }));

    // Native host missing (e.g. Snap Brave): falls back seamlessly to Local Bridge.
    nextBehavior = (_m, p) => queueMicrotask(() => p.die('Specified native messaging host not found.'));
    const r1 = await client.request({ type: 'status' }, { noLaunch: true });
    expect(r1.ok).toBe(true);
    expect(client.transport).toBe('bridge');
    expect(seen.at(-1)).toEqual({ ok: true, transport: 'bridge' });

    // Second call during native backoff goes directly to bridge without spawning native again.
    await client.request({ type: 'status' }, { noLaunch: true });
    expect(chromeMock.runtime.connectNative).toHaveBeenCalledTimes(1);

    // After switching to native .deb and calling probeNativeNow(), upgrades back to Native.
    nextBehavior = null;
    client.probeNativeNow();
    await client.request({ type: 'status' }, { noLaunch: true });
    expect(client.transport).toBe('native');
    expect(seen.at(-1)).toEqual({ ok: true, transport: 'native' });
  });
});
