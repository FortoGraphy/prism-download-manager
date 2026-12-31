import { describe, expect, it } from 'vitest';
import { isAmbiguousManifestCandidate } from '../src/shared/manifest';
import { classifyMedia } from '../src/shared/media';
import { decodeEncodedWords, filenameFromContentDisposition } from '../src/shared/rules';

describe('general-site manifest, media, and filename fixes', () => {
  it('rejects 206 partial responses, Content-Range, and static extensions as manifest candidates', () => {
    expect(
      isAmbiguousManifestCandidate({
        url: 'https://cdn.example.com/api/playback/123',
        contentType: 'text/plain',
        resourceType: 'fetch',
        statusCode: 206,
      }),
    ).toBe(false);
    expect(
      isAmbiguousManifestCandidate({
        url: 'https://cdn.example.com/api/playback/123',
        contentType: 'application/octet-stream',
        resourceType: 'xmlhttprequest',
        contentRange: 'bytes 0-1023/5000',
      }),
    ).toBe(false);
    for (const ext of ['js', 'json', 'png', 'css', 'wasm', 'mp4']) {
      expect(
        isAmbiguousManifestCandidate({
          url: `https://cdn.example.com/video/asset.${ext}`,
          contentType: 'text/plain',
          resourceType: 'fetch',
        }),
      ).toBe(false);
    }
  });

  it('accepts extensionless playback/video endpoints with generic MIME', () => {
    expect(
      isAmbiguousManifestCandidate({
        url: 'https://cdn.example.com/api/playback/abc123',
        contentType: 'text/plain',
        resourceType: 'fetch',
        statusCode: 200,
      }),
    ).toBe(true);
    expect(
      isAmbiguousManifestCandidate({
        url: 'https://cdn.example.com/video/98765',
        contentType: 'application/octet-stream',
        resourceType: 'xmlhttprequest',
        statusCode: 200,
      }),
    ).toBe(true);
  });

  it('classifies dash.mpd MIME, application/ogg, and .cmft segments', () => {
    expect(classifyMedia({ url: 'https://cdn.example.com/out', contentType: 'application/dash.mpd' })).toEqual({
      kind: 'dash',
      streamKind: 'dash',
    });
    expect(classifyMedia({ url: 'https://cdn.example.com/chunk/1.cmft', contentType: 'application/octet-stream' })).toEqual({
      kind: 'segment',
      streamKind: 'direct',
    });
    expect(classifyMedia({ url: 'https://cdn.example.com/clip.ogv', contentType: 'application/ogg' })).toEqual({
      kind: 'video',
      streamKind: 'direct',
    });
    expect(classifyMedia({ url: 'https://cdn.example.com/track.ogg', contentType: 'application/ogg' })).toEqual({
      kind: 'audio',
      streamKind: 'direct',
    });
  });

  it('strips RFC 2231 language tags inside RFC 2047 encoded words', () => {
    expect(decodeEncodedWords('=?UTF-8*en?Q?report_2026.pdf?=')).toBe('report 2026.pdf');
    expect(filenameFromContentDisposition('attachment; filename="=?UTF-8*ja?B?44OG44K544OILnBkZg==?="')).toBe('テスト.pdf');
  });
});
