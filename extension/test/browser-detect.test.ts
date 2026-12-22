import { describe, expect, it } from 'vitest';
import { detectBrowserFromEnv, formatBrowserName, normalizeBrowserName } from '../src/shared/browser';

describe('browser detection', () => {
  it('identifies Brave from userAgentData.brands even when navigator.brave is missing (MV3 worker)', () => {
    expect(
      detectBrowserFromEnv(false, {
        userAgent: 'Mozilla/5.0 Chrome/141.0.0.0 Safari/537.36',
        userAgentData: { brands: [{ brand: 'Chromium' }, { brand: 'Brave' }, { brand: 'Not-A.Brand' }] },
      }),
    ).toBe('brave');
  });

  it('prefers Brave over Google Chrome if both brands appear or when Window confirmed Brave', () => {
    expect(
      detectBrowserFromEnv(false, {
        userAgentData: { brands: [{ brand: 'Google Chrome' }, { brand: 'Brave' }] },
      }),
    ).toBe('brave');

    // Even when Brave spoofs Google Chrome brands, a Window navigator.brave.isBrave() hint wins.
    expect(
      detectBrowserFromEnv(
        false,
        {
          userAgent: 'Mozilla/5.0 Chrome/141.0.0.0 Safari/537.36',
          userAgentData: { brands: [{ brand: 'Google Chrome' }, { brand: 'Chromium' }] },
        },
        'brave',
      ),
    ).toBe('brave');
  });

  it('identifies Chrome, Edge, Opera, Vivaldi, Chromium, and Firefox distinctly', () => {
    expect(detectBrowserFromEnv(true, {})).toBe('firefox');
    expect(
      detectBrowserFromEnv(false, {
        userAgentData: { brands: [{ brand: 'Google Chrome' }, { brand: 'Chromium' }] },
      }),
    ).toBe('chrome');
    expect(
      detectBrowserFromEnv(false, {
        userAgentData: { brands: [{ brand: 'Microsoft Edge' }, { brand: 'Chromium' }] },
      }),
    ).toBe('edge');
    expect(
      detectBrowserFromEnv(false, {
        userAgentData: { brands: [{ brand: 'Opera' }, { brand: 'Chromium' }] },
      }),
    ).toBe('opera');
    expect(
      detectBrowserFromEnv(false, {
        userAgent: 'Mozilla/5.0 Chrome/141.0.0.0 Safari/537.36 Vivaldi/7.0',
      }),
    ).toBe('vivaldi');
    expect(detectBrowserFromEnv(false, { userAgent: 'Mozilla/5.0 Chrome/141.0.0.0' })).toBe('chromium');
  });

  it('normalizes and formats browser names', () => {
    expect(normalizeBrowserName(' Brave ')).toBe('brave');
    expect(normalizeBrowserName('unknown')).toBeNull();
    expect(formatBrowserName('brave')).toBe('Brave');
    expect(formatBrowserName('chrome')).toBe('Chrome');
    expect(formatBrowserName('firefox')).toBe('Firefox');
  });
});
