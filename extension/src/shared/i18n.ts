import english from '../../static/_locales/en/messages.json';
import japanese from '../../static/_locales/ja/messages.json';
import persian from '../../static/_locales/fa/messages.json';
import traditionalChinese from '../../static/_locales/zh_TW/messages.json';
import { api } from './api';
import { STATE_KEY } from './settings';

/**
 * Texts of the extension's own pages and menus. They follow the language chosen in the Prism app
 * (the app sends it in its `hello` reply, see `applyAppSettings`), not the browser's: with the app
 * in Persian the extension speaks Persian even in an English browser. While the app has not told
 * (never connected, an older app) or follows the system, the browser's language is used.
 * The catalogs are bundled, since `chrome.i18n` can only give the browser's own language.
 */
type Message = keyof typeof english;
type Catalog = Record<string, { message: string }>;

export const EXTENSION_LANGUAGES = ['en', 'ja', 'fa', 'zh-TW'] as const;
export type ExtensionLanguage = (typeof EXTENSION_LANGUAGES)[number];

export const CATALOGS: Record<ExtensionLanguage, Catalog> = {
  en: english,
  ja: japanese,
  fa: persian,
  'zh-TW': traditionalChinese,
};

/** Written right to left: the pages mirror (`<html dir="rtl">`). */
const RTL: readonly ExtensionLanguage[] = ['fa'];

const code = (tag: string | undefined): string => {
  const t = tag ?? '';
  // Traditional Chinese (Taiwan, Hong Kong, Macau, Hant) has its own catalog; other
  // Chinese falls back to English, as the extension has no Simplified catalog.
  if (/^zh[-_](hant|tw|hk|mo)\b/i.test(t)) return 'zh-TW';
  return t.split(/[-_]/)[0]?.toLowerCase() ?? '';
};
const known = (c: string): c is ExtensionLanguage => (EXTENSION_LANGUAGES as readonly string[]).includes(c);

/**
 * The language for the app's language setting (`"en"`, `"de"`, … or `""` = the system's), else the
 * browser's. A language the extension has no catalog for shows English.
 */
export function resolveLanguage(setting: string | undefined, browser: string | undefined): ExtensionLanguage {
  const wanted = setting ? code(setting) : code(browser);
  return known(wanted) ? wanted : 'en';
}

const browserLanguage = (): string | undefined => {
  try {
    return api?.i18n?.getUILanguage?.();
  } catch {
    return undefined;
  }
};

let current: ExtensionLanguage = resolveLanguage(undefined, browserLanguage());
const listeners: Array<() => void> = [];

export function getLanguage(): ExtensionLanguage {
  return current;
}

export function isRtl(): boolean {
  return RTL.includes(current);
}

/** Switches to the language of the app's setting (`undefined` = not known yet: the browser's). */
export function setLanguage(setting: string | undefined): ExtensionLanguage {
  const lang = resolveLanguage(setting, browserLanguage());
  if (lang !== current) {
    current = lang;
    listeners.forEach((l) => l());
  }
  return current;
}

/** Called when the language changes after the page started (the app's setting changed). */
export function onLanguageChange(listener: () => void): void {
  listeners.push(listener);
}

const settingOf = (raw: unknown): string | undefined => {
  const language = (raw as { language?: unknown } | null | undefined)?.language;
  return typeof language === 'string' ? language : undefined;
};

let started: Promise<ExtensionLanguage> | undefined;

/**
 * Takes the app's language from the stored state and follows it. Every context (service worker,
 * popup, options, content script) calls this before showing text; later calls get the same promise.
 */
export function initLanguage(): Promise<ExtensionLanguage> {
  return (started ??= follow());
}

async function follow(): Promise<ExtensionLanguage> {
  const storage = api?.storage;
  if (!storage?.local) return current;
  try {
    const r = await storage.local.get(STATE_KEY);
    setLanguage(settingOf(r[STATE_KEY]));
  } catch {
    /* keep the browser's language */
  }
  storage.onChanged?.addListener((changes, area) => {
    if (area === 'local' && changes[STATE_KEY]) setLanguage(settingOf(changes[STATE_KEY].newValue));
  });
  return current;
}

export function t(key: Message, substitutions?: string | string[]): string {
  const values = typeof substitutions === 'string' ? [substitutions] : (substitutions ?? []);
  const text = (CATALOGS[current][key] ?? english[key]).message;
  return text.replace(/\$value(\d+)\$/g, (_, index: string) => values[Number(index) - 1] ?? '');
}

export function setDocumentLanguage(): void {
  document.documentElement.lang = current;
  document.documentElement.dir = isRtl() ? 'rtl' : 'ltr';
}

/** The `<code>` examples each text came with, kept from the first time (a translation may reorder them). */
const markupOf = new WeakMap<HTMLElement, Element[]>();

export function localizeDocument(): void {
  setDocumentLanguage();
  for (const element of document.querySelectorAll<HTMLElement>('[data-i18n]')) {
    const key = element.dataset.i18n as Message;
    let markup = markupOf.get(element);
    if (!markup) markupOf.set(element, (markup = Array.from(element.children)));
    if (!markup.length) {
      element.textContent = t(key);
      continue;
    }
    // Reinsert the existing <code> examples in the order specified by the translation.
    const tokens = markup.map((_, index) => `{code${index}}`);
    const parts = t(key, tokens).split(/(\{code\d+\})/);
    element.replaceChildren(...parts.map((part) => {
      const index = tokens.indexOf(part);
      return index === -1 ? part : markup[index]!.cloneNode(true);
    }));
  }
}
