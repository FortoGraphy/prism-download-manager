/**
 * The request headers of a download as the "Download File" window shows them: typed into four
 * fields, read back from what the browser sent, or pasted from the browser's developer tools.
 */

import type { HeaderSet } from "./types";

/** What the window edits: three fields of their own and a box of `Name: value` lines. */
export interface HeaderFields {
  referer: string;
  userAgent: string;
  cookies: string;
  others: string;
}

type OwnField = "referer" | "userAgent" | "cookies";

/** Headers with a field of their own in the window. */
const OWN_FIELDS: Record<string, OwnField> = {
  referer: "referer",
  "user-agent": "userAgent",
  cookie: "cookies",
};

/** Headers the engine sets itself; typed or pasted ones are left out. */
export const ENGINE_HEADERS = [
  "range",
  "if-range",
  "host",
  "content-length",
  "accept-encoding",
  "connection",
  "transfer-encoding",
];

/** An HTTP header name (RFC 9110 `token`). */
const NAME = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

/** `name: value`, up to the first colon. */
const LINE = /^\s*([^:]+?)\s*:\s?(.*)$/;

/** Splits one `name: value` line, or says it isn't one. */
function readLine(line: string): { name: string; value: string } | null {
  const m = LINE.exec(line);
  // A control character in a value would end the header, or start another.
  if (!m || !NAME.test(m[1]) || /[\x00-\x08\x0a-\x1f\x7f]/.test(m[2])) return null;
  return { name: m[1], value: m[2].trim() };
}

export interface HeaderLines {
  headers: [string, string][];
  /** Lines (counted from 1) that aren't a header. */
  bad: number[];
  /** Headers left out because the engine sets them itself. */
  skipped: string[];
  /** `Referer`, `User-Agent` and `Cookie` lines, for their fields. */
  own: [OwnField, string][];
}

/** Reads the "Other headers" box: one `Name: value` a line, blank lines skipped. */
export function parseHeaderLines(text: string): HeaderLines {
  const out: HeaderLines = { headers: [], bad: [], skipped: [], own: [] };
  text.split(/\r?\n/).forEach((line, i) => {
    if (!line.trim()) return;
    const read = readLine(line);
    if (!read) {
      out.bad.push(i + 1);
      return;
    }
    const lower = read.name.toLowerCase();
    if (ENGINE_HEADERS.includes(lower)) out.skipped.push(read.name);
    else if (OWN_FIELDS[lower]) out.own.push([OWN_FIELDS[lower], read.value]);
    else out.headers.push([read.name, read.value]);
  });
  return out;
}

/** The headers in the window's fields. */
export function toFields(set: HeaderSet | null | undefined): HeaderFields {
  return {
    referer: set?.referer ?? "",
    userAgent: set?.userAgent ?? "",
    cookies: set?.cookies ?? "",
    others: (set?.headers ?? []).map(([k, v]) => `${k}: ${v}`).join("\n"),
  };
}

/** The fields as the app takes them, with what is wrong with them. */
export function fromFields(f: HeaderFields): { set: HeaderSet; bad: number[]; skipped: string[] } {
  const lines = parseHeaderLines(f.others);
  // A Referer, User-Agent or Cookie typed among the others goes to its field, when that is empty.
  const field = (name: OwnField, typed: string) => typed.trim() || lines.own.find(([k]) => k === name)?.[1];
  const set: HeaderSet = { headers: lines.headers };
  const referer = field("referer", f.referer);
  const userAgent = field("userAgent", f.userAgent);
  const cookies = field("cookies", f.cookies);
  if (referer) set.referer = referer;
  if (userAgent) set.userAgent = userAgent;
  if (cookies) set.cookies = cookies;
  return { set, bad: lines.bad, skipped: lines.skipped };
}

/** Puts `Referer: …`, `User-Agent: …` and `Cookie: …` lines of the box into their fields and
 * takes them out of it: each header has one place in the window. */
export function settleFields(f: HeaderFields): HeaderFields {
  const lines = parseHeaderLines(f.others);
  if (!lines.own.length) return f;
  const value = (name: OwnField, typed: string) => typed.trim() || lines.own.find(([k]) => k === name)?.[1] || "";
  const others = f.others
    .split(/\r?\n/)
    .filter((line) => {
      const read = line.trim() ? readLine(line) : null;
      return !read || !OWN_FIELDS[read.name.toLowerCase()];
    })
    .join("\n")
    .replace(/^\n+/, "");
  return { referer: value("referer", f.referer), userAgent: value("userAgent", f.userAgent), cookies: value("cookies", f.cookies), others };
}

/** Folds `name: value` pairs into the app's shape. `null` when there is no header at all. */
function fromPairs(pairs: [string, string][]): HeaderSet | null {
  if (!pairs.length) return null;
  const set: HeaderSet = { headers: [] };
  for (const [name, value] of pairs) {
    const lower = name.toLowerCase();
    const own = OWN_FIELDS[lower];
    if (own) set[own] ??= value;
    else if (!ENGINE_HEADERS.includes(lower) && !set.headers!.some(([k]) => k.toLowerCase() === lower)) set.headers!.push([name, value]);
  }
  return set;
}

/** The lines of a block copied from the browser's tools ("Copy request headers"). The request
 * line, a status line and HTTP/2's `:pseudo` headers aren't headers. */
function blockPairs(text: string): [string, string][] {
  const pairs: [string, string][] = [];
  for (const line of text.split(/\r?\n/)) {
    if (!line.trim() || /^(?:[A-Z]+ \S+ HTTP\/|HTTP\/|:)/.test(line)) continue;
    const read = readLine(line);
    if (read) pairs.push([read.name, read.value]);
  }
  return pairs;
}

/** Splits a command line the way a shell does: what is quoted is one word (inside `"…"` a
 * backslash escapes `"`, `\`, `$` and a backtick; `$'…'` is bash's, with `\xNN` and the like), a
 * backslash or cmd's `^` before a newline continues the line. */
function shellWords(cmd: string): string[] {
  const words: string[] = [];
  let cur = "";
  let started = false;
  let quote: string | null = null;
  let escaped = false;
  const end = () => {
    // `\xNN` escapes are the bytes of UTF-8 text: read back as text.
    const bytes = escaped && [...cur].every((c) => c.charCodeAt(0) <= 0xff);
    if (started) words.push(bytes ? new TextDecoder().decode(Uint8Array.from([...cur].map((c) => c.charCodeAt(0)))) : cur);
    cur = "";
    started = false;
    escaped = false;
  };
  for (let i = 0; i < cmd.length; i++) {
    const c = cmd[i];
    if (quote === "'") {
      if (c === "'") quote = null;
      else cur += c;
    } else if (quote === '"' || quote === "$'") {
      // A quote the backslash branch below let through is escaped; this one closes.
      if ((quote === '"' && c === '"') || (quote === "$'" && c === "'")) quote = null;
      else if (c === "\\" && i + 1 < cmd.length) {
        const n = cmd[++i];
        if (quote === '"') cur += '"\\$`'.includes(n) ? n : `\\${n}`;
        else if (n === "x" && /^[0-9a-f]{2}/i.test(cmd.slice(i + 1, i + 3))) {
          cur += String.fromCharCode(parseInt(cmd.slice(i + 1, i + 3), 16));
          i += 2;
          escaped = true;
        } else if (n === "n") cur += "\n";
        else if (n === "t") cur += "\t";
        else cur += n;
      } else cur += c;
    } else if (c === "$" && cmd[i + 1] === "'") {
      quote = "$'";
      started = true;
      i++;
    } else if (c === "'" || c === '"') {
      quote = c;
      started = true;
    } else if ((c === "\\" || c === "^") && cmd[i + 1] === "\n") {
      i++;
    } else if (/\s/.test(c)) {
      end();
    } else {
      cur += c;
      started = true;
    }
  }
  end();
  return words;
}

/** cURL options that take their value as the next word, and so are not headers. */
const CURL_VALUE_OPTIONS = new Set([
  "--url",
  "-u",
  "--user",
  "-o",
  "--output",
  "-x",
  "--proxy",
  "-m",
  "--max-time",
  "--retry",
  "-X",
  "--request",
  "-d",
  "--data",
  "--data-raw",
  "--data-binary",
  "--data-ascii",
  "--data-urlencode",
  "--cacert",
  "--capath",
  "--cert",
  "--key",
  "-w",
  "--write-out",
]);

/** The headers of a cURL command ("Copy as cURL" in the browser's tools). */
function curlPairs(cmd: string): [string, string][] {
  const pairs: [string, string][] = [];
  const words = shellWords(cmd);
  let i = 1;
  // The next word, when there is one.
  const take = () => (i < words.length ? words[i++] : undefined);
  const header = (value: string | undefined) => {
    const read = value === undefined ? null : readLine(value);
    if (read) pairs.push([read.name, read.value]);
  };
  const own = (name: "Referer" | "User-Agent" | "Cookie", value: string | undefined, file = false) => {
    // `-b` names a cookie file when there is no `name=value` in it.
    if (value && (!file || value.includes("="))) pairs.push([name, value]);
  };
  while (i < words.length) {
    const w = words[i++];
    // The value glued to the flag: `-H'accept: */*'`, `--header='accept: */*'`.
    const glued = /^-H(.+)$/s.exec(w) ?? /^--header=?(.+)$/s.exec(w);
    if (glued) header(glued[1]);
    else if (w === "-H" || w === "--header") header(take());
    else if (w === "-e" || w === "--referer") own("Referer", take());
    else if (w === "-A" || w === "--user-agent") own("User-Agent", take());
    else if (w === "-b" || w === "--cookie") own("Cookie", take(), true);
    else if (CURL_VALUE_OPTIONS.has(w)) take();
  }
  return pairs;
}

/** A PowerShell string: `"…"` with backtick escapes, or `'…'` with `''`. */
const PS_STRING = /"(?:[^"`]|`.)*"|'(?:[^']|'')*'/y;
const PS_GAP = /^[\s,;]*/;

function psUnquote(s: string): string {
  if (s[0] !== '"') return s.slice(1, -1).replace(/''/g, "'");
  return s
    .slice(1, -1)
    .replace(/`(.)/gs, (_, c: string) => (c === "n" ? "\n" : c === "t" ? "\t" : c));
}

/** The headers of a PowerShell `Invoke-WebRequest` ("Copy as PowerShell" in the browser's
 * tools): its `-Headers @{ "name" = "value" … }` and its `-UserAgent`. */
function powershellPairs(text: string): [string, string][] {
  const pairs: [string, string][] = [];
  const table = /-Headers\s*@\{([\s\S]*?)\}/i.exec(text);
  if (table) {
    const body = table[1];
    const skipGap = () => {
      PS_STRING.lastIndex += PS_GAP.exec(body.slice(PS_STRING.lastIndex))![0].length;
    };
    PS_STRING.lastIndex = 0;
    for (;;) {
      skipGap();
      const name = PS_STRING.exec(body);
      if (!name) break;
      skipGap();
      if (body[PS_STRING.lastIndex] !== "=") break;
      PS_STRING.lastIndex++;
      skipGap();
      const value = PS_STRING.exec(body);
      if (!value) break;
      // HTTP/2's `:authority` is the `Host` the engine sets itself.
      if (psUnquote(name[0]).toLowerCase() !== "authority") pairs.push([psUnquote(name[0]), psUnquote(value[0])]);
    }
  }
  const agent = /-UserAgent\s+("(?:[^"`]|`.)*"|'(?:[^']|'')*')/i.exec(text);
  if (agent) pairs.push(["User-Agent", psUnquote(agent[1])]);
  return pairs;
}

/** Reads request headers copied from the browser's developer tools: a block of `Name: value`
 * lines, a cURL command or a PowerShell `Invoke-WebRequest`. `null` when there is no header. */
export function parsePastedHeaders(text: string): HeaderSet | null {
  const t = text.trim();
  if (!t) return null;
  if (/^curl(?:\.exe)?(?:\s|$)/i.test(t)) return fromPairs(curlPairs(t));
  if (/Invoke-(?:WebRequest|RestMethod)\b|^(?:iwr|irm)\b/i.test(t)) return fromPairs(powershellPairs(t));
  return fromPairs(blockPairs(t));
}

/** The pasted headers in the window's fields: what they have replaces the three fields, and the
 * rest joins the other headers, each name once. */
export function mergePasted(current: HeaderFields, parsed: HeaderSet): HeaderFields {
  const present = new Set(parseHeaderLines(current.others).headers.map(([k]) => k.toLowerCase()));
  const added = (parsed.headers ?? []).filter(([k]) => !present.has(k.toLowerCase())).map(([k, v]) => `${k}: ${v}`);
  return {
    referer: parsed.referer ?? current.referer,
    userAgent: parsed.userAgent ?? current.userAgent,
    cookies: parsed.cookies ?? current.cookies,
    others: [current.others.trimEnd(), ...added].filter(Boolean).join("\n"),
  };
}

/** The names of the headers a download goes out with beyond the engine's own, for a list. */
export function headerNames(set: HeaderSet): string[] {
  const names: string[] = [];
  if (set.referer) names.push("Referer");
  if (set.userAgent) names.push("User-Agent");
  if (set.cookies) names.push("Cookie");
  for (const [k] of set.headers ?? []) if (!names.some((n) => n.toLowerCase() === k.toLowerCase())) names.push(k);
  return names;
}
