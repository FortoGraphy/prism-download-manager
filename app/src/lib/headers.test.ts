import { describe, expect, it } from "vitest";
import { fromFields, headerNames, mergePasted, parseHeaderLines, parsePastedHeaders, settleFields, toFields } from "./headers";

const UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";

describe("parsePastedHeaders (request headers copied from the browser's tools)", () => {
  it("reads a block of `Name: value` lines, leaving out what isn't a header or is the engine's", () => {
    const set = parsePastedHeaders(`
GET /v/playlist.m3u8 HTTP/1.1
Host: c.surrit.com
Connection: keep-alive
accept: */*
referer: https://missav.ws/cn/pppe-454
user-agent: ${UA}
cookie: sid=abc; theme=dark
accept-encoding: identity
Origin: https://missav.ws
`);
    expect(set).toEqual({
      referer: "https://missav.ws/cn/pppe-454",
      userAgent: UA,
      cookies: "sid=abc; theme=dark",
      headers: [
        ["accept", "*/*"],
        ["Origin", "https://missav.ws"],
      ],
    });
  });

  it("skips HTTP/2's pseudo headers", () => {
    const set = parsePastedHeaders(":method: GET\n:authority: example.com\n:path: /a\n:scheme: https\nx-real: 1\n");
    expect(set).toEqual({ headers: [["x-real", "1"]] });
  });

  it("reads a cURL command", () => {
    const set = parsePastedHeaders(`curl 'https://c.surrit.com/a/playlist.m3u8' \\
  -H 'accept: */*' \\
  -H 'accept-language: zh-CN,zh;q=0.9' \\
  -b 'sid=abc' \\
  -e 'https://missav.ws/cn/pppe-454' \\
  -H 'sec-ch-ua: "Chromium";v="141", "Not?A_Brand";v="24"' \\
  -H 'user-agent: ${UA}' \\
  --data-raw '' \\
  --compressed`);
    expect(set).toEqual({
      referer: "https://missav.ws/cn/pppe-454",
      userAgent: UA,
      cookies: "sid=abc",
      headers: [
        ["accept", "*/*"],
        ["accept-language", "zh-CN,zh;q=0.9"],
        ["sec-ch-ua", '"Chromium";v="141", "Not?A_Brand";v="24"'],
      ],
    });
  });

  it("takes a header glued to its flag, and no cookie file", () => {
    expect(parsePastedHeaders(`curl https://example.com -H'x-a: 1' --header='x-b: 2' -b cookies.txt`)).toEqual({ headers: [["x-a", "1"], ["x-b", "2"]] });
  });

  it("reads the cmd flavour: `^` continues the line and `\\\"` is a quote", () => {
    const set = parsePastedHeaders('curl "https://example.com" ^\n  -H "sec-ch-ua: \\"Chromium\\";v=\\"141\\"" ^\n  -H "referer: https://example.com/"');
    expect(set).toEqual({ referer: "https://example.com/", headers: [["sec-ch-ua", '"Chromium";v="141"']] });
  });

  it("reads bash's `$'…'`, where text outside ASCII is written as bytes", () => {
    const set = parsePastedHeaders(`curl $'https://example.com/\\xe4\\xb8\\xad' -H $'x-name: \\xe4\\xb8\\xad\\xe6\\x96\\x87' -H $'x-esc: it\\'s'`);
    expect(set).toEqual({ headers: [["x-name", "中文"], ["x-esc", "it's"]] });
  });

  it("reads a PowerShell Invoke-WebRequest", () => {
    const set = parsePastedHeaders(`Invoke-WebRequest -UseBasicParsing -Uri "https://c.surrit.com/a/playlist.m3u8" \`
-Headers @{
"authority"="c.surrit.com"
"accept"="*/*"
"sec-ch-ua"="\`"Chromium\`";v=\`"141\`", \`"Not?A_Brand\`";v=\`"24\`""
"referer"="https://missav.ws/cn/pppe-454"
} \`
-UserAgent "${UA}"`);
    expect(set).toEqual({
      referer: "https://missav.ws/cn/pppe-454",
      userAgent: UA,
      headers: [
        ["accept", "*/*"],
        ["sec-ch-ua", '"Chromium";v="141", "Not?A_Brand";v="24"'],
      ],
    });
  });

  it("keeps each name once, the first value", () => {
    expect(parsePastedHeaders("accept: */*\nAccept: text/html\nhost: a\n")).toEqual({ headers: [["accept", "*/*"]] });
  });

  it("finds nothing when there is nothing", () => {
    expect(parsePastedHeaders("")).toBeNull();
    expect(parsePastedHeaders("hello there")).toBeNull();
    expect(parsePastedHeaders("curl https://example.com --compressed")).toBeNull();
  });
});

describe("the Other headers box", () => {
  it("reads one `Name: value` a line and names the lines that aren't one", () => {
    const lines = parseHeaderLines("X-A: 1\n\nnot a header\nx b: 2\nX-Ctl: a\x01b\nHost: evil\nReferer: https://example.com/");
    expect(lines.headers).toEqual([["X-A", "1"]]);
    expect(lines.bad).toEqual([3, 4, 5]);
    expect(lines.skipped).toEqual(["Host"]);
    expect(lines.own).toEqual([["referer", "https://example.com/"]]);
  });

  it("goes both ways between the fields and what the app takes", () => {
    const fields = { referer: "https://example.com/", userAgent: "", cookies: "sid=1", others: "X-A: 1\nX-B: a: b" };
    const { set, bad, skipped } = fromFields(fields);
    expect(set).toEqual({ referer: "https://example.com/", cookies: "sid=1", headers: [["X-A", "1"], ["X-B", "a: b"]] });
    expect(bad).toEqual([]);
    expect(skipped).toEqual([]);
    expect(toFields(set)).toEqual(fields);
  });

  it("leaves out what is empty, and a header the engine sets itself", () => {
    const { set, skipped } = fromFields({ referer: "  ", userAgent: "", cookies: "", others: "Accept-Encoding: gzip\nX-A: 1" });
    expect(set).toEqual({ headers: [["X-A", "1"]] });
    expect(skipped).toEqual(["Accept-Encoding"]);
  });

  it("takes a Referer, User-Agent or Cookie typed in the box to its field", () => {
    const { set } = fromFields({ referer: "", userAgent: "Typed/1", cookies: "", others: "referer: https://example.com/\nuser-agent: Box/2\ncookie: sid=2" });
    // A field that is filled wins.
    expect(set).toEqual({ referer: "https://example.com/", userAgent: "Typed/1", cookies: "sid=2", headers: [] });
    const settled = settleFields({ referer: "", userAgent: "Typed/1", cookies: "", others: "\nReferer: https://example.com/\nX-A: 1\nUser-Agent: Box/2\n" });
    expect(settled).toEqual({ referer: "https://example.com/", userAgent: "Typed/1", cookies: "", others: "X-A: 1\n" });
    // Nothing of the kind: the text stays as typed.
    expect(settleFields({ referer: "", userAgent: "", cookies: "", others: "X-A: 1\n\n" })).toEqual({ referer: "", userAgent: "", cookies: "", others: "X-A: 1\n\n" });
  });
});

describe("paste into the window", () => {
  it("replaces the three fields with what was copied and adds the other headers once", () => {
    const merged = mergePasted(
      { referer: "https://old/", userAgent: "", cookies: "", others: "x-a: mine\nX-B: 2" },
      { referer: "https://example.com/", userAgent: UA, headers: [["X-A", "1"], ["X-C", "3"]] },
    );
    expect(merged).toEqual({ referer: "https://example.com/", userAgent: UA, cookies: "", others: "x-a: mine\nX-B: 2\nX-C: 3" });
  });

  it("names the headers for a list", () => {
    expect(headerNames({ referer: "https://example.com/", cookies: "sid=1", headers: [["Origin", "x"], ["referer", "y"]] })).toEqual(["Referer", "Cookie", "Origin"]);
    expect(headerNames({})).toEqual([]);
  });
});
