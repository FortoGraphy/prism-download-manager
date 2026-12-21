import { afterEach, describe, expect, it } from 'vitest';
import en from '../static/_locales/en/messages.json';
import fa from '../static/_locales/fa/messages.json';
import ja from '../static/_locales/ja/messages.json';
import zhTW from '../static/_locales/zh_TW/messages.json';
import { getLanguage, isRtl, resolveLanguage, setLanguage, t } from '../src/shared/i18n';
import { normalizeState } from '../src/shared/settings';

const placeholders = (message: string) => [...message.matchAll(/\$(\w+)\$/g)].map((m) => m[1]).sort();

describe('extension translations', () => {
  afterEach(() => {
    setLanguage('en');
  });

  for (const [code, catalog] of [
    ['ja', ja],
    ['fa', fa],
    ['zh-TW', zhTW],
  ] as const) {
    it(`keeps every key and placeholder in the ${code} catalog`, () => {
      expect(Object.keys(catalog).sort()).toEqual(Object.keys(en).sort());
      for (const key of Object.keys(en) as Array<keyof typeof en>) {
        expect(catalog[key].message.trim(), `${code}: ${key}`).not.toBe('');
        expect(placeholders(catalog[key].message), `${code}: ${key}`).toEqual(placeholders(en[key].message));
      }
    });
  }

  it('substitutes values in English and Persian catalogs', () => {
    setLanguage('en');
    expect(t('sentMany', '3')).toBe('Sent 3 items to Prism');
    expect(t('captureMimeTypesHint', ['/', '-', '*'])).toBe('One per line. Entries ending in /, - or * are prefixes.');

    setLanguage('fa');
    expect(getLanguage()).toBe('fa');
    expect(isRtl()).toBe(true);
    expect(t('connected')).toBe('متصل');
    expect(t('sentMany', '3')).toBe('3 مورد به Prism ارسال شد');
    expect(t('captureMimeTypesHint', ['/', '-', '*'])).toBe('هر مورد در یک خط. موارد پایان‌یافته با /، - یا * پیشوند هستند.');
  });

  it('follows the app language setting, falling back to browser or English', () => {
    // Explicit app language wins over browser language.
    expect(resolveLanguage('fa', 'en-US')).toBe('fa');
    expect(resolveLanguage('ja', 'fa-IR')).toBe('ja');
    expect(resolveLanguage('en', 'fa-IR')).toBe('en');
    // Unsupported app language shows English instead of mixing with the browser language.
    expect(resolveLanguage('de', 'fa-IR')).toBe('en');
    // Empty or missing app setting ("Same as the system" / older app) uses the browser language.
    expect(resolveLanguage('', 'fa-IR')).toBe('fa');
    expect(resolveLanguage(undefined, 'fa')).toBe('fa');
    expect(resolveLanguage('', 'ja-JP')).toBe('ja');
    expect(resolveLanguage('', 'de-DE')).toBe('en');
    expect(resolveLanguage(undefined, undefined)).toBe('en');
    // Traditional Chinese has its own catalog; Simplified falls back to English.
    expect(resolveLanguage('zh-TW', 'en-US')).toBe('zh-TW');
    expect(resolveLanguage('', 'zh-TW')).toBe('zh-TW');
    expect(resolveLanguage('', 'zh-Hant-HK')).toBe('zh-TW');
    expect(resolveLanguage('zh', 'zh-TW')).toBe('en');
    expect(resolveLanguage('', 'zh-CN')).toBe('en');
  });

  it('preserves the app language in normalized extension state', () => {
    expect(normalizeState({ language: 'fa' }).language).toBe('fa');
    expect(normalizeState({ language: '' }).language).toBe('');
    expect(normalizeState({}).language).toBeUndefined();
  });
});
