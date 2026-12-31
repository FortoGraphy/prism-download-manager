import { describe, expect, it } from 'vitest';
import { postUrl } from '../src/shared/media';
import { adVideoUrl, isBrowserOnlyTransfer, looksHashedStem, stripSiteNameSuffix } from '../src/shared/media-guards';
import { cleanTitleForPage, isPlaceholderTitle } from '../src/shared/titles';

describe('media-guards', () => {
  it('detects pre-roll ad videos and leaves real videos alone', () => {
    expect(adVideoUrl('https://cdn.example/video.mp4', 'https://tpc.googlesyndication.com/frame')).toBe(true);
    expect(adVideoUrl('https://redirector.gvt1.com/videoplayback?id=1', 'https://site.example/watch')).toBe(true);
    expect(adVideoUrl('https://rr1.googlevideo.com/videoplayback?id=1', 'https://www.youtube.com/watch?v=abc')).toBe(false);
    expect(adVideoUrl('https://v.redd.it/xyz/DASH_720.mp4', 'https://www.reddit.com/r/x/comments/1/t/')).toBe(false);
  });

  it('skips browser-only transfers (Telegram Web, Colab proxy, WeTransfer worker)', () => {
    expect(isBrowserOnlyTransfer('https://web.telegram.org/k/stream/123')).toBe(true);
    expect(isBrowserOnlyTransfer('https://8080-m-s-abc.us.prod.r.colab.dev/file?colab-runtime-proxy-token=tok')).toBe(true);
    expect(isBrowserOnlyTransfer('https://colab.research.google.com/dl/file.zip')).toBe(false);
    expect(isBrowserOnlyTransfer('https://wetransfer.com/download/local-bartender/abc123')).toBe(true);
    expect(isBrowserOnlyTransfer('https://wetransfer.com/download/local-bartender?id=abc123')).toBe(false);
  });

  it('flags hashed stems and strips trailing/leading site names', () => {
    expect(looksHashedStem('a1b2c3d4e5f6a1b2c3d4e5f6')).toBe(true);
    expect(looksHashedStem('Xq9WzK7LmN8pQrStUvWxYz12')).toBe(true);
    expect(looksHashedStem('MicrosoftEdgeEnterpriseX64')).toBe(false);
    expect(isPlaceholderTitle('a1b2c3d4e5f6a1b2c3d4e5f6.mp4')).toBe(true);

    expect(stripSiteNameSuffix('Before The - Short Film | Shortverse', 'https://www.shortverse.com/films/1')).toBe('Before The - Short Film');
    expect(stripSiteNameSuffix('BBC News - Launch Day | BBC', 'https://news.bbc.co.uk/story')).toBe('BBC News - Launch Day');
    expect(cleanTitleForPage('(3) Cool Clip | Example', 'https://www.example.com/v/1')).toBe('Cool Clip');
  });

  it('normalizes Douyin modal_id, Facebook permalink.php, and Vimeo collection URLs', () => {
    expect(postUrl('https://www.douyin.com/discover?modal_id=7301234567890123456', 'https://www.douyin.com/discover')).toBe(
      'https://www.douyin.com/video/7301234567890123456',
    );
    expect(postUrl('https://www.facebook.com/permalink.php?story_fbid=123456789&id=987654&ref=home', 'https://www.facebook.com/')).toBe(
      'https://www.facebook.com/permalink.php?story_fbid=123456789&id=987654',
    );
    expect(postUrl('https://vimeo.com/channels/staffpicks/123456789', 'https://vimeo.com/')).toBe(
      'https://vimeo.com/channels/staffpicks/123456789',
    );
  });

  it('canonicalizes Instagram reels/tv/stories and ignores /reels/audio/ pages', () => {
    expect(postUrl('https://www.instagram.com/reels/audio/123456789/', 'https://www.instagram.com/')).toBeUndefined();
    expect(postUrl('https://www.instagram.com/reels/C8AbCdEf/', 'https://www.instagram.com/')).toBe('https://www.instagram.com/reel/C8AbCdEf');
    expect(postUrl('https://www.instagram.com/user/tv/C8AbCdEf/', 'https://www.instagram.com/')).toBe('https://www.instagram.com/p/C8AbCdEf');
    expect(postUrl('https://www.instagram.com/stories/nasa/1234567890/', 'https://www.instagram.com/')).toBe(
      'https://www.instagram.com/stories/nasa/1234567890',
    );
  });
});
