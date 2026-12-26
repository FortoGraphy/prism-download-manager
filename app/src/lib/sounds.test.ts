import { describe, expect, it } from "vitest";
import { COMPLETE_SOUNDS, customSoundFile, soundFile } from "./sounds";

describe("download complete sounds", () => {
  it("plays the chosen complete sound and the fixed ones for the other kinds", () => {
    expect(soundFile("complete", "kalimba")).toBe("complete-kalimba");
    expect(soundFile("complete", "music-box")).toBe("complete-music-box");
    expect(soundFile("complete", "classic")).toBe("complete");
    expect(soundFile("failed", "kalimba")).toBe("failed");
    expect(soundFile("queue", "kalimba")).toBe("queue");
    expect(soundFile("added", "kalimba")).toBe("complete-pop");
  });

  it("falls back to the classic sound for a missing or unknown choice", () => {
    expect(soundFile("complete")).toBe("complete");
    expect(soundFile("complete", "")).toBe("complete");
    expect(soundFile("complete", "../../etc")).toBe("complete");
  });

  it("ships a file for every choice", () => {
    const ids = COMPLETE_SOUNDS.map((s) => s.id);
    expect(new Set(ids).size).toBe(ids.length);
    const shipped = Object.keys(import.meta.glob("../../public/sounds/*.wav")).map((p) => p.split("/").pop());
    for (const { id } of COMPLETE_SOUNDS) expect(shipped).toContain(`${soundFile("complete", id)}.wav`);
  });

  it("plays a file of one's own only where it was chosen (#67)", () => {
    const s = { customComplete: "C:\s\done.mp3", customFailed: "", customQueue: "/s/q.ogg" };
    expect(customSoundFile(s, "complete", "custom")).toBe("C:\s\done.mp3");
    expect(customSoundFile(s, "complete", "kalimba")).toBeNull();
    expect(customSoundFile(s, "failed", "custom")).toBeNull();
    expect(customSoundFile(s, "queue")).toBe("/s/q.ogg");
    expect(customSoundFile(s, "added", "custom")).toBeNull();
    expect(customSoundFile({ ...s, customAdded: "/s/a.ogg" }, "added", "kalimba")).toBe("/s/a.ogg");
    expect(customSoundFile({ customComplete: " " }, "complete", "custom")).toBeNull();
    // An unknown complete sound (an older version reads "custom") is the classic one.
    expect(soundFile("complete", "custom")).toBe("complete");
  });
});
