import { describe, expect, it } from 'vitest';
import en from '../static/_locales/en/messages.json';
import fa from '../static/_locales/fa/messages.json';
import ja from '../static/_locales/ja/messages.json';
import { t } from '../src/shared/i18n';

const placeholders = (message: string) => [...message.matchAll(/\$(\w+)\$/g)].map((m) => m[1]).sort();

describe('extension translations', () => {
  it('keeps every key and placeholder in the Japanese catalog', () => {
    expect(Object.keys(ja).sort()).toEqual(Object.keys(en).sort());
    for (const key of Object.keys(en) as Array<keyof typeof en>) {
      expect(ja[key].message.trim(), key).not.toBe('');
      expect(placeholders(ja[key].message), key).toEqual(placeholders(en[key].message));
    }
  });

  it('keeps every key and placeholder in the Persian catalog', () => {
    expect(Object.keys(fa).sort()).toEqual(Object.keys(en).sort());
    for (const key of Object.keys(en) as Array<keyof typeof en>) {
      expect(fa[key].message.trim(), key).not.toBe('');
      expect(placeholders(fa[key].message), key).toEqual(placeholders(en[key].message));
    }
  });

  it('substitutes values in the English fallback', () => {
    expect(t('sentMany', '3')).toBe('Sent 3 items to Prism');
    expect(t('captureMimeTypesHint', ['/', '-', '*'])).toBe('One per line. Entries ending in /, - or * are prefixes.');
  });
});