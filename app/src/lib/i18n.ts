// UI translations. The keys are the English texts themselves, so `t()` falls back to the
// English text for anything a language doesn't have (and texts that come from the core can
// be passed through `t()` too). Catalogs live in `src/locales/<code>.json`:
//
//   "Pause all": "Vše pozastavit"
//   "{count} files": { "one": "{count} soubor", "few": "{count} soubory", "other": "{count} souborů" }
//
// Plural entries are picked with Intl.PluralRules by the `count` variable; `en.json` holds the
// English plural forms. `i18n.test.ts` checks that every catalog covers every key the code uses.

import { createElement, Fragment, type ReactNode } from "react";
import type { Calendar } from "./types";
import ar from "../locales/ar.json";
import bn from "../locales/bn.json";
import cs from "../locales/cs.json";
import de from "../locales/de.json";
import el from "../locales/el.json";
import en from "../locales/en.json";
import uk from "../locales/uk.json";
import es from "../locales/es.json";
import fa from "../locales/fa.json";
import fr from "../locales/fr.json";
import hy from "../locales/hy.json";
import id from "../locales/id.json";
import it from "../locales/it.json";
import ja from "../locales/ja.json";
import pl from "../locales/pl.json";
import pt from "../locales/pt.json";
import ru from "../locales/ru.json";
import turkish from "../locales/tr.json";
import vi from "../locales/vi.json";
import zh from "../locales/zh.json";
import zhTW from "../locales/zh-TW.json";

export type PluralEntry = Partial<Record<Intl.LDMLPluralRule, string>>;
export type Catalog = Record<string, string | PluralEntry>;

/** Languages in the Language setting, each named in itself. */
export const LANGUAGES = [
  { code: "en", name: "English" },
  { code: "uk", name: "Українська" },
  { code: "bn", name: "বাংলা" },
  { code: "cs", name: "Čeština" },
  { code: "de", name: "Deutsch" },
  { code: "el", name: "Ελληνικά" },
  { code: "es", name: "Español" },
  { code: "fr", name: "Français" },
  { code: "hy", name: "Հայերեն" },
  { code: "id", name: "Bahasa Indonesia" },
  { code: "it", name: "Italiano" },
  { code: "ja", name: "日本語" },
  { code: "pl", name: "Polski" },
  { code: "pt", name: "Português (Brasil)" },
  { code: "ru", name: "Русский" },
  { code: "tr", name: "Türkçe" },
  { code: "vi", name: "Tiếng Việt" },
  { code: "zh", name: "简体中文" },
  { code: "zh-TW", name: "繁體中文" },
  { code: "ar", name: "العربية" },
  { code: "fa", name: "فارسی" },
] as const;

export type Language = (typeof LANGUAGES)[number]["code"];

export const CATALOGS: Record<Language, Catalog> = { en, uk, bn, cs, de, el, es, fr, hy, id, it, ja, pl, pt, ru, tr: turkish, vi, zh, "zh-TW": zhTW, ar, fa };

/** Languages written right to left: the whole layout mirrors (`<html dir="rtl">`). */
const RTL: readonly Language[] = ["ar", "fa"];

let current: Language = "en";
let calendar: Calendar = "jalali";
let plurals = new Intl.PluralRules("en");

/** The language to use for a setting value ("" = the system's language, else English). */
export function resolveLanguage(setting: string | undefined, preferred: readonly string[] = navigatorLanguages()): Language {
  const known = (code: string): Language | undefined => {
    // Chinese splits by script: Traditional (Taiwan, Hong Kong, Macau, Hant) is zh-TW, Simplified
    // (and a plain "zh") is zh.
    if (/^zh[-_](hant|tw|hk|mo)\b/i.test(code)) return "zh-TW";
    return LANGUAGES.find((l) => l.code === code.toLowerCase().split(/[-_]/)[0])?.code;
  };
  if (setting) return known(setting) ?? "en";
  for (const p of preferred) {
    const k = known(p);
    if (k) return k;
  }
  return "en";
}

function navigatorLanguages(): readonly string[] {
  if (typeof navigator === "undefined") return [];
  return navigator.languages?.length ? navigator.languages : [navigator.language ?? "en"];
}

/** Switches the UI language (from the setting); returns the language now in use. */
export function setLanguage(setting: string | undefined): Language {
  const lang = resolveLanguage(setting);
  if (lang !== current) {
    current = lang;
    plurals = new Intl.PluralRules(lang);
  }
  if (typeof document !== "undefined") {
    document.documentElement.lang = lang;
    document.documentElement.dir = RTL.includes(lang) ? "rtl" : "ltr";
  }
  return lang;
}

export function getLanguage(): Language {
  return current;
}

/** Switches the calendar preference used when the UI language is Persian. */
export function setCalendar(setting: Calendar | undefined): Calendar {
  calendar = setting === "gregorian" ? "gregorian" : "jalali";
  return calendar;
}

/** Whether dates and date pickers should use the Solar Hijri (Jalali) calendar. */
export function isJalaliCalendar(): boolean {
  return current === "fa" && calendar === "jalali";
}

/** Locale for dates and times: the UI language, with Western digits like the rest of the UI. */
export function getLocale(): string {
  if (current === "fa") return `fa-u-ca-${calendar === "gregorian" ? "gregory" : "persian"}-nu-latn`;
  return current === "ar" || current === "bn" ? `${current}-u-nu-latn` : current;
}

type Vars = Record<string, string | number>;

function lookup(key: string, vars?: Vars): string {
  const entry = CATALOGS[current][key] ?? CATALOGS.en[key] ?? key;
  if (typeof entry === "string") return entry;
  const n = Number(vars?.count ?? 0);
  const form = entry[plurals.select(n)] ?? entry.other;
  // A language without this plural entry falls back to the English forms.
  return form ?? (CATALOGS.en[key] as PluralEntry | undefined)?.[n === 1 ? "one" : "other"] ?? key;
}

/** The text for `key` in the current language, with `{name}` placeholders filled in. */
export function t(key: string, vars?: Vars): string {
  const text = lookup(key, vars);
  return vars ? text.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m)) : text;
}

/** Marks a text for translation where it's defined (module-level tables); show it with `t()`. */
export const tk = (key: string): string => key;

/** Like `t`, but placeholders can be React nodes (links, bold text, buttons). */
export function tr(key: string, vars: Record<string, ReactNode>): ReactNode {
  const count = vars.count;
  const text = lookup(key, typeof count === "number" || typeof count === "string" ? { count } : undefined);
  return text.split(/(\{\w+\})/).map((part, i) => {
    const name = /^\{(\w+)\}$/.exec(part)?.[1];
    return createElement(Fragment, { key: i }, name && name in vars ? vars[name] : part);
  });
}