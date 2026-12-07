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
