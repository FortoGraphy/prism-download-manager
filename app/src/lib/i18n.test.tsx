import { isValidElement, type ReactNode } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { CATALOGS as LOADED, type Catalog, LANGUAGES, type Language, type PluralEntry, getLocale, loadLanguage, resolveLanguage, setLanguage, t, tr } from "./i18n";
import { LANGUAGE_PLACES } from "./land";

await Promise.all(LANGUAGES.map(({ code }) => loadLanguage(code)));
const CATALOGS = LOADED as Record<Language, Catalog>;

// The app's own code (no tests, no demo data), as text.
const SOURCES = import.meta.glob(["../**/*.{ts,tsx}", "!../**/*.test.{ts,tsx}", "!../lib/mock.ts"], {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

/** Every literal key passed to t(), tr() or tk() in the app's code. */
function usedKeys(): Map<string, string> {
  const keys = new Map<string, string>();
  const call = /\b(?:t|tr|tk)\(\s*(?:"((?:\\.|[^"\\])*)"|'((?:\\.|[^'\\])*)'|`((?:\\.|[^`\\$])*)`)/g;
  for (const [file, code] of Object.entries(SOURCES)) {
    for (const m of code.matchAll(call)) {
      const raw = m[1] ?? m[2] ?? m[3] ?? "";
      const key = m[1] !== undefined ? (JSON.parse(`"${raw}"`) as string) : raw.replace(/\\(.)/g, "$1");
      keys.set(key, file);
    }
  }
  return keys;
}

const placeholders = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
const forms = (entry: string | PluralEntry) => (typeof entry === "string" ? [entry] : Object.values(entry));

describe("translations", () => {
  const keys = usedKeys();

  it("covers the complete reference catalog in Greek", () => {
    expect(Object.keys(CATALOGS.el).sort()).toEqual(Object.keys(CATALOGS.de).sort());
    for (const key of Object.keys(CATALOGS.en)) {
      expect(Object.keys(CATALOGS.el[key]).sort(), key).toEqual(["one", "other"]);
    }
  });

  it("finds the texts the code translates", () => {
    expect(keys.size).toBeGreaterThan(300);
  });

  for (const { code } of LANGUAGES) {
    if (code === "en") continue;
    it(`${code} has every text, with the same placeholders`, () => {
      const catalog = CATALOGS[code];
      const missing = [...keys.keys()].filter((k) => !(k in catalog));
      expect(missing, `missing in ${code}.json`).toEqual([]);
      for (const [key, entry] of Object.entries(catalog)) {
        for (const form of forms(entry)) {
          expect(placeholders(form), `${code}: ${JSON.stringify(key)}`).toEqual(placeholders(key));
          expect(form.trim(), `${code}: empty translation of ${JSON.stringify(key)}`).not.toBe("");
        }
        if (typeof entry !== "string") expect(entry.other, `${code}: ${key} needs "other"`).toBeTruthy();
      }
    });
    it(`${code} has no texts the code no longer uses`, () => {
      const unused = Object.keys(CATALOGS[code]).filter((k) => !keys.has(k));
      expect(unused, `unused in ${code}.json`).toEqual([]);
    });
  }

  it("plural texts have English forms and plural forms everywhere", () => {
    const pluralKeys = [...keys.keys()].filter((k) => LANGUAGES.some(({ code }) => typeof CATALOGS[code][k] === "object"));
    for (const k of pluralKeys) {
      const en = CATALOGS.en[k] as PluralEntry | undefined;
      expect(en?.one && en?.other, `en.json needs one/other for ${k}`).toBeTruthy();
      expect(placeholders(k), `${k} must use {count}`).toContain("count");
      for (const { code } of LANGUAGES) expect(typeof CATALOGS[code][k], `${code}: ${k} must be plural`).toBe("object");
    }
    for (const k of Object.keys(CATALOGS.en)) expect(keys.has(k), `en.json: unused ${k}`).toBe(true);
  });
});

describe("t()", () => {
  afterEach(() => setLanguage("en"));

  it("picks the setting, else the system language, else English", () => {
    expect(resolveLanguage("de", ["cs-CZ"])).toBe("de");
    expect(resolveLanguage("", ["ja-JP", "it-IT", "en"])).toBe("ja");
    expect(resolveLanguage("ja", ["en-US"])).toBe("ja");
    expect(resolveLanguage("", ["bn-BD"])).toBe("bn");
    expect(resolveLanguage("", ["uk-UA"])).toBe("uk");
    expect(resolveLanguage("", ["bn-IN"])).toBe("bn");
    expect(resolveLanguage("", ["el-GR"])).toBe("el");
    expect(resolveLanguage("", ["hy-AM"])).toBe("hy");
    expect(resolveLanguage("", ["ko-KR", "hy"])).toBe("hy");
    expect(resolveLanguage("", ["pl-PL", "en"])).toBe("pl");
    expect(resolveLanguage("", ["ko-KR", "el-CY"])).toBe("el");
    expect(resolveLanguage("EL_cy", ["en-US"])).toBe("el");
    expect(resolveLanguage("", ["cs"])).toBe("cs");
    expect(resolveLanguage("", ["vi-VN"])).toBe("vi");
    expect(resolveLanguage("", ["vi"])).toBe("vi");
    expect(resolveLanguage("", ["ru-RU"])).toBe("ru");
    expect(resolveLanguage("", ["pt-BR"])).toBe("pt");
    expect(resolveLanguage("", ["pt-PT"])).toBe("pt");
    expect(resolveLanguage("", ["ko-KR"])).toBe("en");
    expect(resolveLanguage("xx", ["cs"])).toBe("en");
    // Simplified Chinese for a Simplified (or plain) Chinese system, Traditional has its own (zh-TW).
    expect(resolveLanguage("", ["zh-CN"])).toBe("zh");
    expect(resolveLanguage("", ["zh"])).toBe("zh");
    expect(resolveLanguage("", ["zh-Hans-HK"])).toBe("zh");
    expect(resolveLanguage("", ["zh-TW", "en"])).toBe("zh-TW");
    expect(resolveLanguage("", ["zh-Hant-HK", "ja"])).toBe("zh-TW");
    expect(resolveLanguage("", ["zh_HK"])).toBe("zh-TW");
    expect(resolveLanguage("zh", ["zh-TW"])).toBe("zh");
  });

  it("falls back to the English text and fills placeholders", () => {
    setLanguage("cs");
    expect(t("A text nobody translated {x}", { x: 5 })).toBe("A text nobody translated 5");
  });

  it("chooses plural forms by language", () => {
    CATALOGS.en["{count} test files"] = { one: "{count} test file", other: "{count} test files" };
    CATALOGS.cs["{count} test files"] = { one: "{count} soubor", few: "{count} soubory", other: "{count} souborů" };
    try {
      expect(t("{count} test files", { count: 1 })).toBe("1 test file");
      expect(t("{count} test files", { count: 3 })).toBe("3 test files");
      setLanguage("cs");
      expect([1, 3, 5].map((count) => t("{count} test files", { count }))).toEqual(["1 soubor", "3 soubory", "5 souborů"]);
      setLanguage("de");
      expect(t("{count} test files", { count: 1 })).toBe("1 test file");
    } finally {
      delete CATALOGS.en["{count} test files"];
      delete CATALOGS.cs["{count} test files"];
    }
  });

  it("uses the Bangla counter with Western digits", () => {
    setLanguage("bn");
    expect(getLocale()).toBe("bn-u-nu-latn");
    expect([0, 1, 2].map((count) => t("{count} files", { count }))).toEqual(["0টি ফাইল", "1টি ফাইল", "2টি ফাইল"]);
  });

  it("uses Armenian with one noun form after numbers", () => {
    setLanguage("hy");
    expect(getLocale()).toBe("hy");
    expect([0, 1, 2, 5].map((count) => t("{count} files", { count }))).toEqual(["0 նիշք", "1 նիշք", "2 նիշք", "5 նիշք"]);
  });

  it("uses Russian plural forms", () => {
    setLanguage("ru");
    try {
      // one / few / many: 1 файл, 2 файла, 5 файлов
      expect([1, 2, 5].map((count) => t("{count} files", { count }))).toEqual(["1 файл", "2 файла", "5 файлов"]);
    } finally {
      setLanguage("en");
    }
  });

  it("places every language on the setup guide's globe", () => {
    for (const { code } of LANGUAGES) expect(LANGUAGE_PLACES[code], code).toBeDefined();
  });

  it("uses Polish plural forms", () => {
    setLanguage("pl");
    try {
      // one / few / many: 1 plik, 2 pliki, 5 plików, and 22 pliki but 12 plików
      expect([0, 1, 2, 5, 12, 22].map((count) => t("{count} files", { count }))).toEqual(["0 plików", "1 plik", "2 pliki", "5 plików", "12 plików", "22 pliki"]);
    } finally {
      setLanguage("en");
    }
  });

  it("uses Portuguese plural forms", () => {
    setLanguage("pt");
    try {
      expect([1, 2].map((count) => t("{count} files", { count }))).toEqual(["1 arquivo", "2 arquivos"]);
    } finally {
      setLanguage("en");
    }
  });

  it("uses Greek singular only for one and interpolates the count", () => {
    setLanguage("el");
    expect([0, 1, 2, 1.5].map((count) => t("{count} files", { count }))).toEqual([
      "0 αρχεία", "1 αρχείο", "2 αρχεία", "1.5 αρχεία",
    ]);
  });

  it("uses the same Japanese counter for every count", () => {
    setLanguage("ja");
    expect([0, 1, 2].map((count) => t("{count} files", { count }))).toEqual(["0 ファイル", "1 ファイル", "2 ファイル"]);
  });

  it("tr() puts React nodes into the text", () => {
    const parts = tr("Click {button} to go on", { button: <b>Next</b> }) as ReactNode[];
    expect(parts).toHaveLength(3);
    const inner = (n: ReactNode) => (isValidElement<{ children: ReactNode }>(n) ? n.props.children : n);
    expect(inner(parts[0])).toBe("Click ");
    expect(isValidElement(inner(parts[1]))).toBe(true);
    expect(inner(parts[2])).toBe(" to go on");
  });
});
