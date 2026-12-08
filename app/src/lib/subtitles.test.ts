import { describe, expect, it } from "vitest";
import { autoSubtitleFor, langMatches, noSubtitlesFor, splitLangs, trackLangs } from "./subtitles";

describe("subtitle languages", () => {
  it("match like the core", () => {
    expect(langMatches("en.*", "en")).toBe(true);
    expect(langMatches("en.*", "en-GB")).toBe(true);
    expect(langMatches("en.*", "zh-Hans")).toBe(false);
    expect(langMatches("pt", "pt-BR")).toBe(true);
    expect(langMatches("PT", "pt")).toBe(true);
    expect(langMatches("zh-Hans", "zh-Hans")).toBe(true);
    expect(langMatches("all", "zh-Hans")).toBe(true);
    expect(langMatches("-live_chat", "live_chat")).toBe(false);
  });

  it("tell when a video has none in the languages asked for (#108)", () => {
    expect(splitLangs("en.*, cs  de")).toEqual(["en.*", "cs", "de"]);
    // The reported video only has Chinese subtitles.
    expect(noSubtitlesFor(splitLangs("en.*"), ["zh-Hans"])).toBe(true);
    expect(noSubtitlesFor(splitLangs("en.*, zh-Hans"), ["zh-Hans"])).toBe(false);
    expect(noSubtitlesFor(splitLangs("en.*"), [])).toBe(true);
  });

  it("read the core's track list, not its indexes (#257)", () => {
    const tracks = [
      { lang: "de", auto: false },
      { lang: "en", auto: true },
      { lang: "en-orig", auto: true },
      { lang: "fr", auto: true },
    ];
    expect(trackLangs(tracks, false)).toEqual(["de"]);
    expect(trackLangs(tracks, true)).toEqual(["en", "en-orig", "fr"]);
    // Keyed by language, as older data had them.
    expect(trackLangs({ en: { auto: false }, cs: { auto: true } }, false)).toEqual(["en"]);
    expect(trackLangs(undefined, false)).toEqual([]);
  });

  it("find the machine-made track the core would take (#257)", () => {
    expect(autoSubtitleFor(splitLangs("en.*"), ["en", "fr"])).toBe(true);
    expect(autoSubtitleFor(splitLangs("en"), ["en-orig"])).toBe(true);
    expect(autoSubtitleFor(splitLangs("cs"), ["en", "fr"])).toBe(false);
    expect(autoSubtitleFor(splitLangs("all"), ["en"])).toBe(false);
  });
});
