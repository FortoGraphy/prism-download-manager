import { describe, expect, it } from "vitest";
import { autoSubtitleFor, langMatches, noSubtitlesFor, subtitleFiles, splitLangs, trackLangs } from "./subtitles";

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

describe("subtitles on their own (#435)", () => {
  const f = (ext: string, protocol?: string) => ({ ext, url: `https://x.test/${ext}`, protocol });
  it("offers what people made and the video's own automatic ones, not every translation", () => {
    const tracks = [
      { lang: "de", auto: false, formats: [f("vtt"), f("srt")] },
      { lang: "en-orig", auto: true, formats: [f("json3"), f("vtt")] },
      { lang: "en", auto: true, formats: [f("vtt")] },
      { lang: "de", auto: true, formats: [f("srt")] },
      { lang: "cs", auto: true, formats: [f("srt")] },
      { lang: "fr", auto: true, formats: [f("srt")] },
    ];
    expect(subtitleFiles(tracks, ["cs"]).map((s) => [s.lang, s.auto, s.ext])).toEqual([
      ["cs", true, "srt"],
      ["de", false, "srt"],
      ["en", true, "vtt"],
    ]);
  });
  it("starts with the languages from Settings, not with the alphabet", () => {
    const tracks = ["ar", "cs", "en-GB", "fr"].map((lang) => ({ lang, auto: false, formats: [f("srt")] }));
    expect(subtitleFiles(tracks, ["en.*"]).map((s) => s.lang)).toEqual(["en-GB", "ar", "cs", "fr"]);
    expect(subtitleFiles(tracks, ["fr", "cs"]).map((s) => s.lang)).toEqual(["fr", "cs", "ar", "en-GB"]);
    expect(subtitleFiles(tracks, ["all"]).map((s) => s.lang)).toEqual(["ar", "cs", "en-GB", "fr"]);
  });
  it("leaves out what isn't one plain file", () => {
    expect(subtitleFiles([{ lang: "en", auto: false, formats: [f("vtt", "m3u8_native"), f("json3")] }], ["en"])).toEqual([]);
    expect(subtitleFiles({ en: { auto: false } }, ["en"])).toEqual([]);
  });
});
