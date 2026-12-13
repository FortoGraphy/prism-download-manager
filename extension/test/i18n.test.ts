import { describe, expect, it } from 'vitest';
import bn from '../static/_locales/bn/messages.json';
import en from '../static/_locales/en/messages.json';
import ja from '../static/_locales/ja/messages.json';
import { t } from '../src/shared/i18n';

const placeholders = (message: string) => [...message.matchAll(/\$(\w+)\$/g)].map((m) => m[1]).sort();

describe('extension translations', () => {
  for (const [language, catalog] of Object.entries({ Bengali: bn, Japanese: ja })) {
    it(`keeps every key and placeholder in the ${language} catalog`, () => {
      expect(Object.keys(catalog).sort()).toEqual(Object.keys(en).sort());
      for (const key of Object.keys(en) as Array<keyof typeof en>) {
        expect(catalog[key].message.trim(), key).not.toBe('');
        expect(placeholders(catalog[key].message), key).toEqual(placeholders(en[key].message));
      }
    });
  }

  it('substitutes values in the English fallback', () => {
    expect(t('sentMany', '3')).toBe('Sent 3 items to Prism');
    expect(t('captureMimeTypesHint', ['/', '-', '*'])).toBe('One per line. Entries ending in /, - or * are prefixes.');
  });
});
