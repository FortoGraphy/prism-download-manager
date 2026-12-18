import { describe, expect, it } from 'vitest';
import { VIDEO_BUTTON_CSS } from '../src/content/styles';

// #369: Chromium keeps a video in the GPU's overlay (RTX Video Super Resolution and HDR need it)
// only while nothing drawn over it has to read its pixels. The blurred, see-through button broke it.
describe('the video button stays plain', () => {
  const css = VIDEO_BUTTON_CSS.replace(/\/\*[\s\S]*?\*\//g, '');
  it('has no backdrop-filter, filter or shadow', () => {
    expect(css).not.toMatch(/backdrop-filter/);
    expect(css).not.toMatch(/(^|[\s;{])filter\s*:/m);
    expect(css).not.toMatch(/box-shadow|text-shadow|drop-shadow|blur\(/);
  });
  it('animates nothing for ever but the spinner of the open menu', () => {
    const endless = [...css.matchAll(/([^{}]+)\{[^}]*\binfinite\b[^}]*\}/g)].map((m) => m[1]!.trim());
    expect(endless).toEqual(['.spin']);
  });
  it('draws the button and its menu on a solid background', () => {
    const glass = /\.glass\s*\{([^}]*)\}/.exec(css)?.[1] ?? '';
    expect(glass).toMatch(/background:\s*#[0-9a-f]{6}\s*;/i);
  });
});
