import { describe, expect, it } from 'vitest';
import type { BatchRequest } from '../src/shared/protocol';
import { buildSingleImageBatch } from '../src/background/send-image';

const base = {
  pageUrl: 'https://gallery.test/album/42',
  title: 'Album 42 | Gallery',
  url: 'https://cdn.gallery.test/a/DSC_2001.jpg?v=9#zoom',
  userAgent: 'Mozilla/5.0 Prism-E2E',
  incognito: false,
};

describe('buildSingleImageBatch', () => {
  it('produces exactly one protocol-shaped batch item', () => {
    const msg: BatchRequest = buildSingleImageBatch({ ...base, text: 'DSC 2001 sunset' });
    expect(msg).toEqual<BatchRequest>({
      type: 'batch',
      kind: 'images',
      pageUrl: base.pageUrl,
      title: base.title,
      userAgent: base.userAgent,
      incognito: false,
      items: [
        {
          url: base.url,
          kind: 'image',
          referrer: base.pageUrl,
          filename: 'DSC_2001.jpg',
          text: 'DSC 2001 sunset',
        },
      ],
    });
  });

  it('omits text entirely when there is none', () => {
    const msg = buildSingleImageBatch(base);
    expect(Object.keys(msg.items[0]!).sort()).toEqual(['filename', 'kind', 'referrer', 'url']);
  });

  it('keeps a single-item shape with no header maps', () => {
    const msg = buildSingleImageBatch({ ...base, incognito: true });
    expect(msg.incognito).toBe(true);
    expect(msg.items).toHaveLength(1);
    expect(msg.items[0]).not.toHaveProperty('headers');
    expect(msg.items[0]).not.toHaveProperty('cookies');
    expect(msg).not.toHaveProperty('cookie');
  });
});
