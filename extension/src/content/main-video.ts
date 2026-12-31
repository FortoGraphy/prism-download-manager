import type { PlayingInfo } from '../shared/messages';

const sourceOf = (v: HTMLVideoElement): string => v.currentSrc || v.src || v.querySelector('source')?.src || '';

/** The video playing `src`, or the only one on the page: another video's subtitles are never taken. */
export function mainVideo(src: string): PlayingInfo | undefined {
  const videos = [...document.querySelectorAll('video')].filter((v) => {
    const r = v.getBoundingClientRect();
    return r.width >= 160 && r.height >= 90;
  });
  const exact = videos.find((v) => sourceOf(v) === src);
  const v = exact ?? (videos.length === 1 ? videos[0] : undefined);
  if (!v) return undefined;
  return {
    exact: !!exact,
    tracks: [...v.querySelectorAll('track')]
      .filter((t) => (t.kind === 'subtitles' || t.kind === 'captions') && t.src)
      .map((t) => ({ url: t.src, lang: t.srclang || t.label })),
  };
}
