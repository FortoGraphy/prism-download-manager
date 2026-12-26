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

/** The languages of a probe's subtitle tracks: the people-made ones, or the machine-made ones
 *  (`auto`). The core sends a list of tracks; older data had them keyed by language. */
export function trackLangs(tracks: unknown, auto: boolean): string[] {
  const list: { lang?: unknown; auto?: unknown }[] = Array.isArray(tracks)
    ? tracks
    : Object.entries(tracks && typeof tracks === "object" ? tracks : {}).map(([lang, t]) => ({ lang, auto: (t as { auto?: unknown } | null)?.auto }));
  const langs = list.flatMap((t) => (t && typeof t.lang === "string" && !!t.auto === auto ? [t.lang] : []));
  return [...new Set(langs)];
}

/** A machine-made track the core would take (`select_subtitles`): the language itself or its
 *  untranslated `-orig` track, never for `all` (#257). */
export const autoSubtitleFor = (patterns: string[], auto: string[]): boolean =>
  patterns.some((p) => {
    const base = p.trim().replace(/\.\*$/, "").toLowerCase();
    if (!base || base === "all" || base.startsWith("-")) return false;
    return auto.some((lang) => {
      const l = lang.toLowerCase();
      return l === base || l === `${base}-orig`;
    });
  });

/** None of the video's subtitles is in the languages asked for (#108). */
export const noSubtitlesFor = (patterns: string[], available: string[]): boolean =>
  !available.some((lang) => patterns.some((p) => langMatches(p, lang)));

export interface SubtitleFile {
  lang: string;
  auto: boolean;
  ext: string;
  url: string;
}

const SUBTITLE_EXTS = ["srt", "vtt", "ass", "ttml"];

/** The subtitles that can be downloaded on their own (#435): every language made by people, and of
 *  the machine-made ones the video's own language and the ones asked for (`patterns`), not a
 *  hundred translations. The languages asked for come first, in their order: the window offers
 *  the first one. The best format of each: SRT, which plays almost everywhere, first. */
export function subtitleFiles(tracks: unknown, patterns: string[]): SubtitleFile[] {
  if (!Array.isArray(tracks)) return [];
  const out: SubtitleFile[] = [];
  for (const auto of [false, true]) {
    for (const t of tracks as { lang?: unknown; auto?: unknown; formats?: unknown }[]) {
      if (typeof t?.lang !== "string" || !!t.auto !== auto || !Array.isArray(t.formats)) continue;
      const lang = t.lang;
      if (auto && !lang.endsWith("-orig") && !autoSubtitleFor(patterns, [lang])) continue;
      const base = lang.replace(/-orig$/, "");
      if (out.some((o) => o.lang === base)) continue;
      const usable = (t.formats as { ext?: string; url?: string; protocol?: string | null }[]).filter((f) => /^https?:/.test(f.url ?? "") && !/m3u8|dash/.test(f.protocol ?? ""));
      const best = SUBTITLE_EXTS.map((e) => usable.find((f) => f.ext === e)).find(Boolean);
      if (best) out.push({ lang: base, auto, ext: best.ext!, url: best.url! });
    }
  }
  const rank = (f: SubtitleFile) => {
    const i = patterns.findIndex((p) => langMatches(p, f.lang));
    return i < 0 ? patterns.length : i;
  };
  return out.sort((a, b) => rank(a) - rank(b));
}
