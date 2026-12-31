import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { describeProblem } from "../lib/problems";
import { ProblemBoundary } from "./Problem";

afterEach(() => vi.unstubAllGlobals());

describe("an error in the log", () => {
  it("names the server, not what was downloaded", () => {
    expect(describeProblem("could not open https://user:pw@files.example.com/private/film.mkv?token=abc now")).toBe("could not open https://files.example.com/… now");
    expect(describeProblem("magnet:?xt=urn:btih:abcdef&dn=film failed")).toBe("magnet:… failed");
  });

  it("keeps where in Prism it happened", () => {
    vi.stubGlobal("location", { host: "tauri.localhost" });
    const e = new RangeError("Invalid time value");
    e.stack = "RangeError: Invalid time value\n    at rows (http://tauri.localhost/assets/index-abc.js:12:34)";
    expect(describeProblem(e)).toBe("RangeError: Invalid time value\n    at rows (/assets/index-abc.js:12:34)");
  });

  it("copes with anything that can be thrown", () => {
    expect(describeProblem(undefined)).toBe("undefined");
    expect(describeProblem(null)).toBe("null");
    expect(describeProblem({ code: 5 })).toBe('{"code":5}');
  });
});

describe("a view that can't be drawn (#566)", () => {
  const broken = (quiet?: boolean) => {
    const boundary = new ProblemBoundary({ children: "the view", quiet });
    expect(boundary.render()).toBe("the view");
    boundary.state = ProblemBoundary.getDerivedStateFromError(new RangeError("Invalid time value"));
    return renderToStaticMarkup(boundary.render());
  };

  it("leaves a message with a way on, not an empty window", () => {
    const html = broken();
    expect(html).toContain("<h1>Something went wrong</h1>");
    expect(html).toContain("RangeError: Invalid time value");
    expect(html.match(/<button/g)).toHaveLength(2);
  });

  it("says nothing where the window itself still works", () => {
    expect(broken(true)).toBe("");
  });
});
