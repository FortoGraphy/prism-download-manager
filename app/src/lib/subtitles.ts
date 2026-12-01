// Subtitle languages as the core picks them (`prism_video::plan::lang_matches`): `all`, a prefix
// with `.*` (`en.*`), or a language with its variants (`pt` matches `pt-BR`).

export function langMatches(pattern: string, lang: string): boolean {
  const p = pattern.trim();
  if (!p || p.startsWith("-")) return false;
  if (p === "all") return true;
  if (p.endsWith(".*")) return lang.startsWith(p.slice(0, -2));
  const l = lang.toLowerCase();
  const q = p.toLowerCase();
  return l === q || l.startsWith(`${q}-`);
}

/** The patterns typed under Subtitle languages ("en.*, cs" or "en.* cs"). */
export const splitLangs = (text: string): string[] => text.split(/[\s,]+/).filter(Boolean);

/** None of the video's subtitles is in the languages asked for (#108). */
export const noSubtitlesFor = (patterns: string[], available: string[]): boolean =>
  !available.some((lang) => patterns.some((p) => langMatches(p, lang)));
