import { describe, expect, it } from 'vitest';
import {
  isAmbiguousManifestCandidate,
  parseDashManifest,
  parseHlsManifest,
  parseIsoDuration,
} from '../src/shared/manifest';
import { parseMp4Head, scoreMp4Match } from '../src/shared/mp4';
import { parseDeclaredVideos, pickBestDeclared } from '../src/shared/declared';
import { inferSubtitleMeta, isSubtitleResponse, mergeSubtitles } from '../src/shared/subtitles';
import { visibleMedia, type MediaItem } from '../src/shared/media';
import { buildInlineMediaRules, chromiumMajor, inlineExcludedHosts } from '../src/background/inline-rule';
import { defaultState } from '../src/shared/settings';

function box(type: string, payload: Uint8Array): Uint8Array {
  const out = new Uint8Array(8 + payload.length);
  const view = new DataView(out.buffer);
  view.setUint32(0, out.length, false);
  for (let i = 0; i < 4; i++) out[4 + i] = type.charCodeAt(i);
  out.set(payload, 8);
  return out;
}

function concat(...parts: Uint8Array[]): Uint8Array {
  const total = parts.reduce((s, p) => s + p.length, 0);
  const out = new Uint8Array(total);
  let off = 0;
  for (const p of parts) {
    out.set(p, off);
    off += p.length;
  }
  return out;
}

function buildSyntheticMp4(opts: { durationSec: number; height: number; audio: boolean }): Uint8Array {
  const ftyp = box('ftyp', new Uint8Array([0x69, 0x73, 0x6f, 0x6d, 0, 0, 0, 0]));

  const mvhdPayload = new Uint8Array(100);
  const mvhdView = new DataView(mvhdPayload.buffer);
  mvhdView.setUint32(12, 1000, false); // timescale = 1000
  mvhdView.setUint32(16, opts.durationSec * 1000, false);
  const mvhd = box('mvhd', mvhdPayload);

  const tkhdPayload = new Uint8Array(84);
  const tkhdView = new DataView(tkhdPayload.buffer);
  tkhdView.setUint32(80, opts.height << 16, false); // 16.16 fixed-point height
  const videHdlrPayload = new Uint8Array(24);
  for (let i = 0; i < 4; i++) videHdlrPayload[8 + i] = 'vide'.charCodeAt(i);
  const videoTrak = box('trak', concat(box('tkhd', tkhdPayload), box('mdia', box('hdlr', videHdlrPayload))));

  const parts = [mvhd, videoTrak];
  if (opts.audio) {
    const sounHdlrPayload = new Uint8Array(24);
    for (let i = 0; i < 4; i++) sounHdlrPayload[8 + i] = 'soun'.charCodeAt(i);
    parts.push(box('trak', box('mdia', box('hdlr', sounHdlrPayload))));
  }

  return concat(ftyp, box('moov', concat(...parts)));
}

describe('manifest inspection', () => {
  it('detects ambiguous and mis-typed manifest candidates without spamming random APIs', () => {
    expect(
      isAmbiguousManifestCandidate({
        url: 'https://cdn.example/api/playlist?id=99',
        contentType: 'text/plain',
        resourceType: 'xmlhttprequest',
      }),
    ).toBe(true);
    expect(
      isAmbiguousManifestCandidate({
        url: 'https://svt.example/dash-full.mpd',
        contentType: 'application/json',
        resourceType: 'xmlhttprequest',
      }),
    ).toBe(true);
    expect(
      isAmbiguousManifestCandidate({
        url: 'https://cdn.example/api/user/profile',
        contentType: 'text/plain',
        resourceType: 'xmlhttprequest',
      }),
    ).toBe(false);
    expect(
      isAmbiguousManifestCandidate({
        url: 'https://cdn.example/playlist.m3u8',
        contentType: 'application/vnd.apple.mpegurl',
        resourceType: 'xmlhttprequest',
      }),
    ).toBe(false);
  });

  it('parses HLS master, AES-128 non-DRM, DRM, live, and trick-play playlists', () => {
    const master = `#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720
720p/index.m3u8?token=abc
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080
1080p/index.m3u8?token=xyz
#EXT-X-MEDIA:TYPE=AUDIO,URI="audio/en.m3u8"`;
    const m = parseHlsManifest(master, 'https://cdn.example/v/master.m3u8');
    expect(m).toMatchObject({
      kind: 'hls',
      heights: [1080, 720],
      drm: false,
      live: false,
      trickPlay: false,
      children: [
        'https://cdn.example/v/720p/index.m3u8',
        'https://cdn.example/v/1080p/index.m3u8',
        'https://cdn.example/v/audio/en.m3u8',
      ],
    });

    const aes = `#EXTM3U
#EXT-X-KEY:METHOD=AES-128,URI="key.bin"
#EXTINF:6.0,
seg1.ts
#EXT-X-ENDLIST`;
    expect(parseHlsManifest(aes, 'https://cdn.example/a.m3u8')).toMatchObject({
      drm: false,
      live: false,
      duration: 6,
    });

    const drm = `#EXTM3U
#EXT-X-KEY:METHOD=SAMPLE-AES,KEYFORMAT="com.apple.streamingkeydelivery"
#EXTINF:4.0,
seg1.ts`;
    expect(parseHlsManifest(drm, 'https://cdn.example/d.m3u8')).toMatchObject({
      drm: true,
      live: true,
    });

    const trick = `#EXTM3U
#EXT-X-I-FRAMES-ONLY
#EXTINF:2.0,
iframe.ts`;
    expect(parseHlsManifest(trick, 'https://cdn.example/t.m3u8')?.trickPlay).toBe(true);
  });

  it('parses DASH MPD duration, heights, live type, and ContentProtection DRM', () => {
    expect(parseIsoDuration('PT1H2M3.5S')).toBe(3724);
    const mpd = `<MPD type="static" mediaPresentationDuration="PT2M30S">
      <Period><AdaptationSet><Representation height="1080"/><Representation height="720"/></AdaptationSet></Period>
    </MPD>`;
    expect(parseDashManifest(mpd)).toMatchObject({
      kind: 'dash',
      heights: [1080, 720],
      duration: 150,
      drm: false,
      live: false,
    });
    const drmMpd = `<mpd type="dynamic"><ContentProtection schemeIdUri="urn:uuid:edef8ba9"/></mpd>`;
    expect(parseDashManifest(drmMpd)).toMatchObject({ kind: 'dash', drm: true, live: true });
  });

  it('hides child variant playlists already referenced by a master playlist', () => {
    const list: MediaItem[] = [
      {
        key: 'master',
        url: 'https://cdn.example/v/master.m3u8?s=1',
        kind: 'hls',
        streamKind: 'hls',
        name: 'master.m3u8',
        children: ['https://cdn.example/v/720p.m3u8'],
        ts: 1,
      },
      {
        key: 'child',
        url: 'https://cdn.example/v/720p.m3u8?s=2',
        kind: 'hls',
        streamKind: 'hls',
        name: '720p.m3u8',
        ts: 2,
      },
    ];
    expect(visibleMedia(list).map((m) => m.key)).toEqual(['master']);
  });
});

describe('ISO BMFF mp4 header parser', () => {
  it('reads duration, tracks, and height from synthetic MP4 via ranged reads', async () => {
    const bytes = buildSyntheticMp4({ durationSec: 125, height: 1080, audio: true });
    const head = await parseMp4Head(async (start, len) => bytes.subarray(start, Math.min(bytes.length, start + len)), bytes.length);
    expect(head).toEqual({ duration: 125, hasVideo: true, hasAudio: true, height: 1080 });
    expect(scoreMp4Match(head!, { duration: 125.4, height: 1080 })).toBeGreaterThan(80);
    expect(scoreMp4Match(head!, { duration: 12, height: 1080 })).toBe(-1);
    expect(scoreMp4Match(head!, { isAudio: true })).toBe(-1);
  });

  it('rejects non-MP4 data', async () => {
    const garbage = new TextEncoder().encode('<!doctype html><html></html>');
    const head = await parseMp4Head(async (start, len) => garbage.subarray(start, start + len), garbage.length);
    expect(head).toBeNull();
  });
});

describe('declared video metadata', () => {
  it('extracts JSON-LD VideoObject, og:video, and twitter:player and prefers direct streams', () => {
    const list = parseDeclaredVideos(
      {
        metaTags: [
          { key: 'og:title', content: 'Demo Clip' },
          { key: 'og:video', content: 'https://embed.example/player/1' },
          { key: 'twitter:player:stream', content: 'https://cdn.example/clip.mp4' },
        ],
        jsonLd: [
          '{broken json',
          JSON.stringify({
            '@context': 'https://schema.org',
            '@graph': [{ '@type': 'VideoObject', name: 'LD Clip', contentUrl: 'https://cdn.example/ld.m3u8' }],
          }),
        ],
      },
      'https://site.example/watch',
    );
    expect(list).toHaveLength(3);
    expect(pickBestDeclared(list)?.url).toBe('https://cdn.example/ld.m3u8');
  });
});

describe('subtitles', () => {
  it('detects real subtitles, filters noise/YouTube timedtext, infers lang, and merges cleanly', () => {
    expect(isSubtitleResponse('https://cdn.example/subs/en.vtt', 'text/vtt')).toBe(true);
    expect(isSubtitleResponse('https://cdn.example/thumbnails/sprite.vtt', 'text/vtt')).toBe(false);
    expect(isSubtitleResponse('https://cdn.example/subs/seg-12.vtt', 'text/vtt')).toBe(false);
    expect(isSubtitleResponse('https://www.youtube.com/api/timedtext?v=abc', 'text/xml')).toBe(false);

    expect(inferSubtitleMeta('https://cdn.example/subs/movie.pt-BR.srt')).toEqual({ ext: 'srt', lang: 'pt-BR' });
    expect(inferSubtitleMeta('https://cdn.example/caption.php?lang=ja', 'text/vtt')).toEqual({ ext: 'vtt', lang: 'ja' });

    const merged = mergeSubtitles(
      [{ url: 'https://cdn.example/a.en.vtt', ext: 'vtt', label: 'English' }],
      [{ url: 'https://cdn.example/a.en.vtt', ext: 'vtt', referer: 'https://site.example/' }],
    );
    expect(merged).toHaveLength(1);
    expect(merged[0]).toMatchObject({ url: 'https://cdn.example/a.en.vtt', lang: 'en', label: 'English', referer: 'https://site.example/' });
  });
});

describe('inline media DNR rule', () => {
  it('skips Chromium < 128 (header condition bug in 123–127) and builds rules on >= 128', () => {
    expect(chromiumMajor({ userAgent: 'Mozilla/5.0 Chrome/126.0.0.0 Safari/537.36' })).toBe(126);
    expect(
      chromiumMajor({ userAgentData: { brands: [{ brand: 'Chromium', version: '131' }] }, userAgent: '' }),
    ).toBe(131);

    const st = {
      ...defaultState(),
      captureInlineMedia: true,
      pausedSites: ['paused.example'],
      settings: { ...defaultState().settings, excludedSites: ['excluded.example', 'https://path.example/x/*'] },
    };
    expect(buildInlineMediaRules(st, 127)).toEqual([]);
    const rules = buildInlineMediaRules(st, 130);
    expect(rules).toHaveLength(2);
    const hosts = inlineExcludedHosts(st);
    expect(hosts).toContain('paused.example');
    expect(hosts).toContain('excluded.example');
    expect(hosts).toContain('instagram.com');
    expect(hosts).not.toContain('path.example');
  });
});
