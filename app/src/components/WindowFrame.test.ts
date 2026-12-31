import { describe, expect, it } from "vitest";
import { isPlainEnter } from "./WindowFrame";

const key = (over: object = {}) => ({ key: "Enter", defaultPrevented: false, repeat: false, isComposing: false, ctrlKey: false, altKey: false, metaKey: false, shiftKey: false, target: null, ...over });
const inside = (...matches: string[]) => ({ closest: (selector: string) => (selector.split(", ").some((s) => matches.includes(s)) ? {} : null) }) as unknown as EventTarget;

describe("Enter in a download window", () => {
  it("starts the download from an empty place and from a line of text", () => {
    expect(isPlainEnter(key())).toBe(true);
    expect(isPlainEnter(key({ target: inside("input") }))).toBe(true);
  });

  it("stays with what has its own use for it", () => {
    for (const s of ["button", "a", "select", "textarea", "[role=listbox]"]) expect(isPlainEnter(key({ target: inside(s) }))).toBe(false);
    expect(isPlainEnter(key({ defaultPrevented: true }))).toBe(false);
  });

  it("isn't a held key, a shortcut or the end of a composed word", () => {
    for (const over of [{ repeat: true }, { isComposing: true }, { ctrlKey: true }, { shiftKey: true }, { key: " " }]) expect(isPlainEnter(key(over))).toBe(false);
  });
});
