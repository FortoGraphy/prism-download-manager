import { describe, expect, it } from "vitest";
import { motionReduced } from "../lib/store";
import type { Settings } from "../lib/types";

// Vitest stubs CSS imports, so read the stylesheets from disk (the app has no Node typings).
declare const process: { getBuiltinModule(id: "node:fs"): { readFileSync(path: URL, encoding: "utf8"): string } };
const read = (rel: string) => process.getBuiltinModule("node:fs").readFileSync(new URL(rel, import.meta.url), "utf8");
const base = read("./base.css");
const components = read("./components.css");
const shell = read("../styles/shell.css");

/** The declarations of every rule whose selector list is exactly `selector`, one after another. */
const rule = (css: string, selector: string): string => {
  const parts = `\n${css}`.split(`\n${selector} {`).slice(1);
  if (!parts.length) throw new Error(`no rule for ${selector}`);
  return parts.map((p) => p.slice(0, p.indexOf("}"))).join(" ");
};

// #396: a download's window stays open for as long as the download runs, so it draws only when
// something changes. Seven to sixteen percent of an RX 580 went on a window that tweened its bars
// and looped its shimmer at 60 frames a second.
describe("drawing only what changes (#396)", () => {
  it("download windows loop nothing and move their bars ten times a second", () => {
    expect(rule(base, 'html:not([data-window="main"]) .progress[data-state="active"] .progress__fill::after')).toContain("display: none");
    expect(rule(base, 'html:not([data-window="main"]) .status-dot--live')).toContain("animation: none");
    const pace = rule(base, 'html:not([data-window="main"])');
    const [ms, steps] = [/--dur-progress: (\d+)ms/, /--progress-steps: (\d+)/].map((re) => Number(re.exec(pace)?.[1]));
    expect((steps * 1000) / ms).toBeLessThanOrEqual(10);
    // A bar that moves at any other pace would draw the window 60 times a second again.
    for (const css of [base, components, shell]) {
      for (const line of css.split("\n").filter((l) => l.includes("var(--dur-progress)") && !l.includes("opacity"))) {
        expect(line).toContain("var(--dur-progress) steps(var(--progress-steps))");
      }
    }
  });

  it("bars in the list glide and loop in steps", () => {
    expect(rule(base, ".progress__fill")).toMatch(/transition: transform .*steps\(/);
    expect(rule(base, '.progress[data-state="active"] .progress__fill::after')).toContain("steps(");
    expect(rule(components, ".status-dot--live")).toContain("steps(");
  });

  it("the opaque window frame blurs nothing behind it, except on the preview's pretend desktop", () => {
    expect(rule(shell, ".wframe.glass-strong")).toContain("backdrop-filter: none");
    expect(rule(shell, ".preview-desktop .wframe.glass-strong")).toContain("backdrop-filter: blur(");
  });

  it("a minimized or hidden window pauses its animations", () => {
    const asleep = rule(base, ".is-asleep *, .is-asleep *::before, .is-asleep *::after");
    expect(asleep).toContain("animation-play-state: paused !important");
    expect(asleep).toContain("transition: none !important");
  });
});

describe("lightweight mode (#396)", () => {
  const appearance = (patch: Partial<Settings["appearance"]>) => ({ motion: "full", ...patch }) as Settings["appearance"];

  it("drops glass, shadows and transitions", () => {
    const tokens = rule(base, "html.lightweight");
    for (const shadow of ["--shadow-1", "--shadow-2", "--shadow-3", "--shadow-4", "--shadow-sheet", "--glass-shadow"]) {
      expect(tokens).toMatch(new RegExp(`${shadow}: (none|0 0 0 1px var\\(--border-[a-z]+\\));`));
    }
    expect(rule(base, ".lightweight .glass,\n.lightweight .glass-strong,\n.lightweight .glass-subtle")).toContain("backdrop-filter: none");
    expect(rule(base, ".lightweight *, .lightweight *::before, .lightweight *::after")).toContain("transition: none !important");
  });

  it("reduces motion whatever the motion setting says", () => {
    expect(motionReduced(appearance({ motion: "full" }))).toBe(false);
    expect(motionReduced(appearance({ motion: "reduced" }))).toBe(true);
    expect(motionReduced(appearance({ motion: "full", lightweight: true }))).toBe(true);
    expect(motionReduced(appearance({ motion: "system", lightweight: true }))).toBe(true);
  });
});
