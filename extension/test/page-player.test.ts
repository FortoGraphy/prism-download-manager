import { beforeEach, expect, it, vi } from 'vitest';
import type { PlayingInfo } from '../src/shared/messages';

let answers: Array<PlayingInfo | undefined> = [];
vi.stubGlobal('chrome', {
  runtime: {},
  storage: { local: { get: async () => ({}) }, onChanged: { addListener: () => {} } },
  webNavigation: { getAllFrames: async () => answers.map((_, frameId) => ({ frameId })) },
  tabs: { sendMessage: async (_tab: number, _msg: object, { frameId }: { frameId: number }) => answers[frameId] },
});
const { languageTag, subtitleKind, subtitlesFor } = await import('../src/background/page-player');
const tab = { id: 1, incognito: false } as chrome.tabs.Tab;
const src = 'https://cdn.example/film.mp4';
const track = (lang: string) => ({ url: `https://cdn.example/${lang}.vtt`, lang });
const fetched = vi.fn(async (url: string) => new Response(url.includes('page') ? '<html>-->' : 'WEBVTT\n\n00:01.000 --> 00:02.000\nHello'));
beforeEach(() => { fetched.mockClear(); vi.stubGlobal('fetch', fetched); });

it('takes real subtitles only', () => {
  const cue = '00:01.000 --> 00:02.000\nHello';
  expect(subtitleKind(`\uFEFFWEBVTT\n\n${cue}`)).toBe('vtt');
  expect(subtitleKind('1\r\n00:00:01,000 --> 00:00:02,000\r\nHello')).toBe('srt');
  expect(subtitleKind('WEBVTT\n\n00:01.000 --> 00:02.000\nsprite.jpg#xywh=0,0,160,90')).toBeUndefined();
  expect(subtitleKind('<!doctype html><p>--></p>')).toBeUndefined();
  expect(['en', 'pt_BR', 'English', '../x'].map(languageTag)).toEqual(['en', 'pt-br', 'sub', 'sub']);
});

it('reads the tracks of the video that was sent', async () => {
  answers = [{ exact: false, tracks: [track('de')] }, { exact: true, tracks: [track('en'), track('page'), track('en')] }];
  expect((await subtitlesFor(tab, src)).map((f) => f.lang)).toEqual(['en', 'en-2']);
});

it('takes none when it is unclear which video they belong to, or in a private window', async () => {
  answers = [{ exact: false, tracks: [track('de')] }, { exact: false, tracks: [track('en')] }];
  expect(await subtitlesFor(tab, src)).toEqual([]);
  answers = [{ exact: true, tracks: [track('en')] }];
  expect(await subtitlesFor({ ...tab, incognito: true }, src)).toEqual([]);
  expect(fetched).not.toHaveBeenCalled();
});
