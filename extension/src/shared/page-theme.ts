/**
 * Clean-room page light/dark theme detection for the floating Download button.
 */

export interface RgbaColor {
  r: number;
  g: number;
  b: number;
  a: number;
  luminance: number;
}

function linearize(channel: number): number {
  return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
}

/** Parse `rgb(...)`, `rgba(...)`, or `#rgb`/`#rrggbb` into normalized RGBA + WCAG luminance. */
export function parseCssColor(raw: string | undefined): RgbaColor | null {
  if (!raw) return null;
  const s = raw.trim().toLowerCase();
  let r = 0;
  let g = 0;
  let b = 0;
  let a = 1;
  if (s === 'transparent') {
    return { r: 0, g: 0, b: 0, a: 0, luminance: 0 };
  }
  const rgbMatch = /^rgba?\(\s*([\d.]+%?)\s*[,\s]\s*([\d.]+%?)\s*[,\s]\s*([\d.]+%?)(?:\s*[,/]\s*([\d.]+%?))?\s*\)$/.exec(s);
  if (rgbMatch) {
    const part = (v: string, max: number) => (v.endsWith('%') ? parseFloat(v) / 100 : parseFloat(v) / max);
    r = Math.min(1, Math.max(0, part(rgbMatch[1]!, 255)));
    g = Math.min(1, Math.max(0, part(rgbMatch[2]!, 255)));
    b = Math.min(1, Math.max(0, part(rgbMatch[3]!, 255)));
    if (rgbMatch[4] !== undefined) a = Math.min(1, Math.max(0, part(rgbMatch[4], 1)));
  } else {
    const hexMatch = /^#([0-9a-f]{3}|[0-9a-f]{6})$/.exec(s);
    if (!hexMatch) return null;
    const h = hexMatch[1]!;
    if (h.length === 3) {
      r = parseInt(h[0]! + h[0]!, 16) / 255;
      g = parseInt(h[1]! + h[1]!, 16) / 255;
      b = parseInt(h[2]! + h[2]!, 16) / 255;
    } else {
      r = parseInt(h.slice(0, 2), 16) / 255;
      g = parseInt(h.slice(2, 4), 16) / 255;
      b = parseInt(h.slice(4, 6), 16) / 255;
    }
  }
  const luminance = 0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b);
  return { r, g, b, a, luminance };
}

function schemeFromDeclaration(raw: string | undefined): boolean | null {
  if (!raw) return null;
  const s = raw.toLowerCase();
  const hasLight = /(^|\s)light(\s|$)/.test(s);
  const hasDark = /(^|\s)dark(\s|$)/.test(s);
  return hasLight === hasDark ? null : hasDark;
}

/**
 * Determine whether the button should render in dark mode:
 * 1) Explicit `color-scheme` CSS or `<meta name="color-scheme">`
 * 2) First opaque ancestor background color behind the video
 * 3) First opaque ancestor text color (light text implies dark backdrop)
 * 4) Fallback to OS `systemDark`
 */
export function isPageDark(
  declaredSchemes: Array<string | undefined>,
  ancestors: Array<{ backgroundColor?: string; color?: string }>,
  systemDark: boolean,
): boolean {
  for (const decl of declaredSchemes) {
    const parsed = schemeFromDeclaration(decl);
    if (parsed !== null) return parsed;
  }
  let textColor: RgbaColor | null = null;
  for (const anc of ancestors) {
    const bg = parseCssColor(anc.backgroundColor);
    if (bg && bg.a >= 0.9) return bg.luminance < 0.4;
    if (!textColor) textColor = parseCssColor(anc.color);
  }
  if (textColor && textColor.a >= 0.9 && textColor.luminance > 0.6) return true;
  return Boolean(systemDark);
}
