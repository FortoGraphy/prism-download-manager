/** The quality one click on the video button takes, when the video offers a choice. */
import { qualityHeight } from './media';
import type { VideoOption } from './messages';

/** Browser-local (like the button's position): 0 = show the menu. */
export const QUALITY_KEY = 'prism.preferredQuality';
export const QUALITIES = [2160, 1440, 1080, 720, 480, 360];

export const normalizeQuality = (v: unknown): number => (QUALITIES.includes(Number(v)) ? Number(v) : 0);

/** The height an option names: its stream's, else the one its label starts with (`1080p60 · MP4`). */
export function optionHeight(o: VideoOption): number {
  return qualityHeight(o.stream?.quality) || Number(/^(\d{3,4})p/.exec(o.label)?.[1] ?? 0);
}

/**
 * The best quality up to `preferred`, else the lowest above it. Only among the video's own options:
 * other streams in the tab can be ads. Undefined when none names its quality.
 */
export function preferredOption(options: VideoOption[], preferred: number): VideoOption | undefined {
  if (!preferred) return undefined;
  const own = options.filter((o) => (o.group === 'element' || o.group === 'video') && optionHeight(o) > 0);
  const upTo = own.filter((o) => optionHeight(o) <= preferred);
  const best = (list: VideoOption[], better: (a: number, b: number) => boolean) =>
    list.reduce<VideoOption | undefined>((a, b) => (!a || better(optionHeight(b), optionHeight(a)) ? b : a), undefined);
  return best(upTo, (b, a) => b > a) ?? best(own, (b, a) => b < a);
}
