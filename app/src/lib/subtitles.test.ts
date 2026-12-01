import { describe, expect, it } from "vitest";
import { langMatches, noSubtitlesFor, splitLangs } from "./subtitles";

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
});
