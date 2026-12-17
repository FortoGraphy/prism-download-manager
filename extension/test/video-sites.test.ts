import { describe, expect, it } from 'vitest';
import { DEFAULT_VIDEO_SITES } from '../src/shared/settings';

// The app sends its own list once connected, so the two copies must not drift apart (an
// embedded youtube-nocookie.com player lost its formats that way). No Node typings here.
declare const process: { getBuiltinModule(id: 'node:fs'): { readFileSync(path: URL, encoding: 'utf8'): string } };
const rust = process.getBuiltinModule('node:fs').readFileSync(new URL('../../crates/prism-core/src/manager/capture.rs', import.meta.url), 'utf8');

// Sites the app has already while the extension's own copy waits for its next store update.
// They work meanwhile, since the connected extension uses the app's list. When the extension
// catches up, the second test fails: empty this list then.
const APP_AHEAD = ['douyin.com', 'kick.com'];

describe('video sites', () => {
  const block = /const VIDEO_SITES: &\[&str\] = &\[([\s\S]*?)\];/.exec(rust)?.[1] ?? '';
  const app = [...block.matchAll(/"([^"]+)"/g)].map((m) => m[1] ?? '');

  it('match the app list (crates/prism-core/src/manager/capture.rs VIDEO_SITES)', () => {
    expect(app.length).toBeGreaterThan(10);
    expect(app.filter((s) => !APP_AHEAD.includes(s)).sort()).toEqual([...DEFAULT_VIDEO_SITES].sort());
  });

  it('list only sites the app has and the extension still lacks as ahead', () => {
    for (const s of APP_AHEAD) {
      expect(app).toContain(s);
      expect(DEFAULT_VIDEO_SITES).not.toContain(s);
    }
  });
});
