import { useEffect, useRef, useState } from "react";
import { Checkbox, Segmented, Select, TextArea, TextField } from "../components/Controls";
import { RecentDirs } from "../components/RecentDirs";
import { LogoMark } from "../components/LogoMark";
import { openMenuAt } from "../components/MenuHost";
import { FileTile } from "../components/Visuals";
import { WindowFrame } from "../components/WindowFrame";
import { ZipContents } from "../components/ZipContents";
import { Icon } from "../design/icons";
import { actions } from "../lib/actions";
import { api, onCoreEvent } from "../lib/api";
import { formatBytes, hostOf } from "../lib/format";
import { fromFields, mergePasted, parsePastedHeaders, settleFields, toFields, type HeaderFields } from "../lib/headers";
import { t } from "../lib/i18n";
import { folderFor, fullPath, ownFolderName } from "../lib/paths";
import { showInFolderLabel } from "../lib/platform";
import { categoryIcon, displayName, statusView } from "../lib/present";
import { useApp, useCategoriesShown } from "../lib/store";
import type { CaptureInfo, HeaderTest, StartMode } from "../lib/types";
import { attempt } from "../lib/ui";
import { copyText, pickFolder, readClipboardText, win } from "../lib/win";

const ZIP_TYPES = new Set(["application/zip", "application/x-zip-compressed", "application/x-zip"]);

/** A ZIP over HTTP(S): its list of files can be read before downloading it. */
const isZip = (c: CaptureInfo) => c.kind === "http" && (/\.zip$/i.test(c.fileName) || ZIP_TYPES.has((c.mime ?? "").split(";")[0].trim().toLowerCase()));

/** The headers of a download the window can edit: everything but FTP, which has none. */
const hasHeaders = (c: CaptureInfo | null) => !!c && c.kind !== "ftp";

const NO_HEADERS: HeaderFields = { referer: "", userAgent: "", cookies: "", others: "" };

/** What testing the headers came to, in a line: what the address has. */
function triedSummary(test: HeaderTest): string {
  if (test.file) {
    return [test.file.size != null ? formatBytes(test.file.size) : null, test.file.resumable ? t("Resumable") : t("Not resumable"), test.file.mime?.split(";")[0]].filter(Boolean).join(" · ");
  }
  const heights = (test.stream?.variants ?? []).map((v) => v.height).filter((h): h is number => h != null);
  return [test.stream?.kind.toUpperCase(), heights.length ? [...new Set(heights)].join(", ") : String(test.stream?.variants.length)].filter(Boolean).join(" · ");
}

export default function CaptureWindow({ id }: { id: string }) {
  const [cap, setCap] = useState<CaptureInfo | null>(null);
  const [missing, setMissing] = useState(false);
  const [name, setName] = useState("");
  const [dir, setDir] = useState("");
  const [category, setCategory] = useState("");
  const [desc, setDesc] = useState("");
  const [user, setUser] = useState("");
  const [pass, setPass] = useState("");
  const [conflict, setConflict] = useState<"rename" | "overwrite">("rename");
  const [remember, setRemember] = useState(false);
  // "Put it in its own folder" (#223): Downloads/Example/Example.zip.
  const [ownFolder, setOwnFolder] = useState(false);
  const [more, setMore] = useState(true);
  const [free, setFree] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const touched = useRef({ name: false, dir: false, category: false });
  // The request headers the download goes out with ("Request headers" in the window).
  const [hdr, setHdr] = useState<HeaderFields>(NO_HEADERS);
  const [hdrOpen, setHdrOpen] = useState(false);
  const hdrTouched = useRef(false);
  // The user opened or closed the section themselves: it stays as they left it.
  const hdrChosen = useRef(false);
  const hdrsRef = useRef<HTMLDivElement>(null);
  // The description as it stands, for the event callback that outlives renders.
  const descNow = useRef("");
  const [rememberSite, setRememberSite] = useState(false);
  const [testing, setTesting] = useState(false);
  const [test, setTest] = useState<HeaderTest | null>(null);
  const [hdrNote, setHdrNote] = useState("");
  const categories = useApp((s) => s.categories);
  const showCats = useCategoriesShown();
  // The same address already in the list (#221): point to it before a second copy starts.
  const already = useApp((s) => (cap?.already ? s.items[cap.already] : undefined));
  const queues = useApp((s) => s.queues);

  // Shows the request headers: an empty description folds up to make room for them.
  const showHeaders = () => {
    if (!descNow.current.trim()) setMore(false);
    setHdrOpen(true);
  };

  const apply = (c: CaptureInfo) => {
    setCap(c);
    if (!touched.current.name) setName(c.fileName);
    if (!touched.current.category) setCategory(c.category);
    if (!touched.current.dir) setDir(c.saveDir);
    setDesc((d) => d || c.description);
    if (!hdrTouched.current) setHdr(toFields(c));
    // A server that refused the link: where to say what it wants is open.
    if (c.probeError && !hdrChosen.current) showHeaders();
  };

  useEffect(() => {
    void api.getCapture(id).then((c) => (c ? apply(c) : setMissing(true)), () => setMissing(true));
    let off: (() => void) | undefined;
    void onCoreEvent((e) => {
      if (e.type === "captureUpdated" && e.payload.id === id) apply(e.payload);
    }).then((u) => (off = u));
    return () => off?.();
  }, [id]);

  useEffect(() => {
    descNow.current = desc;
  }, [desc]);

  // The window scrolls to the headers when they open.
  useEffect(() => {
    if (hdrOpen) hdrsRef.current?.scrollIntoView({ block: "nearest" });
  }, [hdrOpen]);

  useEffect(() => {
    if (!dir) return;
    const timer = window.setTimeout(() => void api.freeSpace(dir).then(setFree, () => setFree(null)), 250);
    return () => window.clearTimeout(timer);
  }, [dir]);

  const close = () => void win.close();
  const cancel = () => {
    void api.cancelCapture(id);
    close();
  };
  const withHeaders = hasHeaders(cap);
  const edit = (patch: Partial<HeaderFields>) => {
    hdrTouched.current = true;
    setHdr((h) => ({ ...h, ...patch }));
    setHdrNote("");
  };
  // The fields as the app takes them, with what is wrong with them.
  const built = withHeaders ? fromFields(hdr) : null;
  const runTest = async () => {
    if (!built || built.bad.length) return;
    setTesting(true);
    setTest(null);
    setHdrNote("");
    const r = await attempt(api.testCaptureHeaders(id, built.set), t("Could not test the request headers"));
    setTesting(false);
    setTest(r ?? null);
  };
  // Request headers copied from the browser's developer tools: a block of lines, a cURL
  // command or a PowerShell one.
  const paste = async () => {
    const parsed = parsePastedHeaders(await readClipboardText());
    if (!parsed) {
      setHdrNote(t("No request headers found on the clipboard. Copy them from the browser's developer tools."));
      return;
    }
    edit(mergePasted(hdr, parsed));
  };
  const confirm = async (mode: StartMode) => {
    if (!cap) return;
    if (built?.bad.length) {
      hdrChosen.current = true;
      setHdrOpen(true);
      setHdrNote(t("Line {line} is not a header. Write it as Name: value, or remove it.", { line: built.bad.join(", ") }));
      return;
    }
    setBusy(true);
    const item = await attempt(
      api.confirmCapture({
        id,
        mode,
        fileName: name.trim() || cap.fileName,
        saveDir: ownFolder && dir.trim() ? fullPath(dir.trim(), ownFolderName(name.trim() || cap.fileName)) : dir,
        category,
        description: desc,
        username: user || undefined,
        password: pass || undefined,
        rememberDir: remember && !ownFolder,
        conflict: cap.exists ? conflict : undefined,
        headers: built?.set,
        rememberHeaders: !!built && rememberSite,
      }),
      t("Could not add the download"),
    );
    setBusy(false);
    if (item) close();
  };

  if (missing)
    return (
      <WindowFrame kind="capture" title={t("Download file")}>
        <div className="wempty">
          <Icon name="info" size={22} />
          <p>{t("This download was already handled or cancelled.")}</p>
          <button type="button" className="btn" onClick={close}>
            {t("Close")}
          </button>
        </div>
      </WindowFrame>
    );

  const lowSpace = cap?.size != null && free != null && free < cap.size;

  return (
    <WindowFrame kind="capture" title={t("Download file")} icon={<LogoMark size={18} glass="indigo" />} onClose={cancel} className="capture">
      <div className="wbody">
        <div className="field">
          <span className="field__label">{t("Address")}</span>
          <div className="withbtn">
            <div className="input input--readonly">
              <Icon name="link" size={15} />
              <span className="input__value t-mono selectable" title={cap?.url}>
                {cap?.url ?? "…"}
              </span>
            </div>
            <button type="button" className="btn btn--icon" aria-label={t("Copy address")} data-tip={t("Copy address")} onClick={() => cap && void copyText(cap.url)}>
              <Icon name="copy" size={15} />
            </button>
          </div>
        </div>

        <div className="filecard">
          {cap ? <FileTile item={{ fileName: name || cap.fileName, kind: cap.kind, category, media: null }} size={44} /> : <span className="file-tile" style={{ width: 44, height: 44 }} />}
          <div className="grow">
            <input
              className="fname"
              value={name}
              aria-label={t("File name")}
              spellCheck={false}
              onChange={(e) => {
                touched.current.name = true;
                setName(e.target.value);
              }}
            />
            <div className="tags">
              {cap?.probing ? (
                <span className="badge badge--accent">
                  <Icon name="retry" size={11} strokeWidth={2.2} className="anim-spin" /> {t("Checking…")}
                </span>
              ) : cap?.probeError ? (
                <span className="badge badge--danger" data-tip={cap.probeError}>
                  <Icon name="status-error" size={11} strokeWidth={2.2} /> {cap.probeError.length > 36 ? `${cap.probeError.slice(0, 36)}…` : cap.probeError}
                </span>
              ) : cap?.resumable ? (
                <span className="badge badge--success">
                  <Icon name="check" size={11} strokeWidth={2.4} /> {t("Resumable")}
                </span>
              ) : cap ? (
                <span className="badge badge--warning" data-tip={t("The server does not support ranges: one connection, restarts from zero if interrupted")}>
                  <Icon name="warning" size={11} strokeWidth={2.2} /> {t("Not resumable")}
                </span>
              ) : null}
              {cap?.mime && <span className="badge">{cap.mime.split(";")[0]}</span>}
              {cap && <span className="badge">{hostOf(cap.finalUrl || cap.url) || cap.kind.toUpperCase()}</span>}
            </div>
          </div>
          <div className="big tnum">
            {cap?.probing && cap.size == null ? "…" : cap?.size == null ? t("N/A") : formatBytes(cap.size)}
            <small className={lowSpace ? "text-danger" : undefined}>{free != null ? t("{size} free", { size: formatBytes(free) }) : ""}</small>
          </div>
        </div>

        {cap && isZip(cap) && cap.resumable && <ZipContents captureId={id} dir={dir} />}

        {cap?.needsAuth && (
          <div className="authbox">
            <Icon name="lock-closed" size={16} className="text-warning" />
            <TextField value={user} onChange={setUser} label={t("User name")} placeholder={t("User name")} icon="user" />
            <TextField value={pass} onChange={setPass} label={t("Password")} placeholder={t("Password")} type="password" icon="key" onEnter={() => void api.reprobeCapture(id, user, pass)} />
            <button type="button" className="btn" onClick={() => void attempt(api.reprobeCapture(id, user, pass), t("Could not retry"))}>
              {t("Retry")}
            </button>
          </div>
        )}

        {already && (
          <div className="conflict already">
            <Icon name="info" size={16} className="text-info" />
            <span>{t("Already in your list: {name} ({status})", { name: already.fileName, status: statusView(already).label })}</span>
            {already.status === "completed" && (
              <button type="button" className="btn btn--sm" onClick={() => actions.reveal(already.id)}>
                {showInFolderLabel()}
              </button>
            )}
            <button type="button" className="btn btn--sm" onClick={() => actions.details(already.id)}>
              {t("Details")}
            </button>
          </div>
        )}
        {cap?.exists && (
          <div className="conflict">
            <Icon name="warning" size={16} className="text-warning" />
            <span>{t("A file with this name already exists.")}</span>
            <Segmented
              size="sm"
              label={t("When the file exists")}
              value={conflict}
              onChange={setConflict}
              options={[
                { value: "rename", label: t("Keep both") },
                { value: "overwrite", label: t("Overwrite") },
              ]}
            />
          </div>
        )}

        <div className={`row-save${showCats ? "" : " nocat"}`}>
          <div className="field">
            <span className="field__label">{t("Save to")}</span>
            <div className="withbtn">
              <TextField
                value={dir}
                onChange={(v) => {
                  touched.current.dir = true;
                  setDir(v);
                }}
                icon="folder"
                label={t("Save folder")}
              />
              <button
                type="button"
                className="btn"
                onClick={async () => {
                  const p = await pickFolder(dir);
                  if (p) {
                    touched.current.dir = true;
                    setDir(p);
                  }
                }}
              >
                {t("Browse…")}
              </button>
              <RecentDirs
                current={dir}
                onPick={(d) => {
                  touched.current.dir = true;
                  setDir(d);
                }}
              />
            </div>
          </div>
          {showCats && (
            <div className="field">
              <span className="field__label">{t("Category")}</span>
              <Select
                label={t("Category")}
                value={category}
                onChange={(v) => {
                  touched.current.category = true;
                  setCategory(v);
                  if (!touched.current.dir) setDir(folderFor(v, dir));
                }}
                options={categories.map((c) => ({ value: c.id, label: displayName(c.name), icon: categoryIcon(c) }))}
              />
            </div>
          )}
        </div>

        <div className="checks">
          <span className="checks__group">
            {showCats && (
              <Checkbox checked={remember} onChange={setRemember}>
                {t("Remember this folder for {category}", { category: displayName(categories.find((c) => c.id === category)?.name ?? "") || t("this category") })}
              </Checkbox>
            )}
            <Checkbox checked={ownFolder} onChange={setOwnFolder}>
              <span data-tip={dir.trim() ? fullPath(fullPath(dir.trim(), ownFolderName(name.trim() || cap?.fileName || "")), name.trim() || cap?.fileName || "") : undefined}>{t("Put it in its own folder")}</span>
            </Checkbox>
          </span>
          <span className="checks__group">
            {withHeaders && (
              <button
                type="button"
                className="disclose"
                aria-expanded={hdrOpen}
                onClick={() => {
                  hdrChosen.current = true;
                  if (hdrOpen) setHdrOpen(false);
                  else showHeaders();
                }}
              >
                <Icon name={hdrOpen ? "chevron-down" : "chevron-right"} size={12} strokeWidth={2.2} /> {t("Request headers")}
              </button>
            )}
            <button type="button" className="disclose" aria-expanded={more} onClick={() => setMore(!more)}>
              <Icon name={more ? "chevron-down" : "chevron-right"} size={12} strokeWidth={2.2} /> {t("Description")}
            </button>
          </span>
        </div>

        {withHeaders && hdrOpen && (
          <div className="hdrs" ref={hdrsRef}>
            <div className="row2">
              <div className="field">
                <span className="field__label">{t("Source page (Referer)")}</span>
                <TextField value={hdr.referer} onChange={(referer) => edit({ referer })} label={t("Source page (Referer)")} icon="globe" mono placeholder="https://example.com/page" />
                <span className="field__hint">{t("The page the link was on. Needed when a server only answers requests coming from its own site.")}</span>
              </div>
              <div className="field">
                <span className="field__label">{t("User agent")}</span>
                <TextField value={hdr.userAgent} onChange={(userAgent) => edit({ userAgent })} label={t("User agent")} mono placeholder={t("Default")} />
                <span className="field__hint">{t("Empty = the default")}</span>
              </div>
            </div>
            <div className="field">
              <span className="field__label">{t("Cookies")}</span>
              <TextField value={hdr.cookies} onChange={(cookies) => edit({ cookies })} label={t("Cookies")} icon="key" mono placeholder="name=value; other=value" />
              <span className="field__hint">{t("Optional — paste a Cookie header to reuse a browser session.")}</span>
            </div>
            <div className="field">
              <span className="field__label">{t("Other headers")}</span>
              <textarea
                className="textarea t-mono"
                rows={3}
                spellCheck={false}
                aria-label={t("Other headers")}
                placeholder="Name: value"
                value={hdr.others}
                onChange={(e) => edit({ others: e.target.value })}
                onBlur={() => setHdr(settleFields)}
              />
              <span className="field__hint">{t("One per line, as Name: value. Referer, User-Agent and Cookie have their own fields above.")}</span>
            </div>
            <div className="hdrs__actions">
              <button type="button" className="btn" onClick={() => void paste()}>
                <Icon name="copy" size={15} /> {t("Paste headers")}
              </button>
              <span className="spacer" />
              <button type="button" className="btn" disabled={testing || !!built?.bad.length} onClick={() => void runTest()}>
                {testing ? <Icon name="retry" size={15} className="anim-spin" /> : <Icon name="check" size={15} />} {testing ? t("Testing…") : t("Test headers")}
              </button>
            </div>
            {(hdrNote || !!built?.bad.length || !!built?.skipped.length) && (
              <span className={"field__hint" + (hdrNote || built?.bad.length ? " text-danger" : "")}>
                {hdrNote || (built?.bad.length ? t("Line {line} is not a header. Write it as Name: value, or remove it.", { line: built.bad.join(", ") }) : t("Left out, the engine sets them itself: {names}", { names: built?.skipped.join(", ") ?? "" }))}
              </span>
            )}
            {test && !testing && (
              <div className="hdrs__result">
                <div className="hdrs__verdict">
                  {test.error ? (
                    <span className="badge badge--danger" data-tip={test.error}>
                      <Icon name="status-error" size={11} strokeWidth={2.2} /> {test.error.length > 36 ? `${test.error.slice(0, 36)}…` : test.error}
                    </span>
                  ) : (
                    <>
                      <span className="badge badge--success">
                        <Icon name="check" size={11} strokeWidth={2.4} /> {t("Works")}
                      </span>
                      <span>{triedSummary(test)}</span>
                    </>
                  )}
                </div>
                <ul className="hdrs__attempts">
                  {test.attempts.map((a, i) => (
                    <li key={i}>
                      <span className="t-mono hdrs__agent" title={a.userAgent}>
                        {a.userAgent}
                      </span>
                      <span className={a.status < 400 ? "text-success" : "text-danger"}>HTTP {a.status}</span>
                    </li>
                  ))}
                </ul>
                {test.attempts.length > 1 && <span className="field__hint">{t("The server refused the first name. The download goes out as the last one.")}</span>}
              </div>
            )}
            <Checkbox checked={rememberSite} onChange={setRememberSite}>
              <span data-tip={t("Saved in Settings → Connection. The next link for this site opens with them.")}>{t("Always use these headers for {host}", { host: hostOf(cap?.url ?? "") })}</span>
            </Checkbox>
          </div>
        )}
        {more && <TextArea value={desc} onChange={setDesc} label={t("Description")} placeholder={t("Optional note shown in the list")} />}
      </div>

      <footer className="dialog__footer">
        <div className="split">
          <button type="button" className="btn" disabled={!cap || busy} onClick={() => confirm({ type: "later" })}>
            <Icon name="status-scheduled" size={15} /> {t("Download later")}
          </button>
          <button
            type="button"
            className="btn"
            aria-label={t("More start options")}
            disabled={!cap || busy}
            onClick={(e) =>
              openMenuAt(e.currentTarget, [
                { label: t("Download later"), icon: "status-scheduled", onSelect: () => void confirm({ type: "later" }) },
                { label: t("Add to queue"), icon: "queue", submenu: queues.map((q) => ({ label: displayName(q.name), icon: q.running ? "start-queue" : "queue", onSelect: () => void confirm({ type: "queue", queueId: q.id }) })) },
              ])
            }
          >
            <Icon name="chevron-down" size={13} strokeWidth={2.2} />
          </button>
        </div>
        <span className="spacer" />
        <button type="button" className="btn btn--ghost" onClick={cancel}>
          {t("Cancel")}
        </button>
        <button type="button" className="btn btn--primary" disabled={!cap || busy || lowSpace} onClick={() => confirm({ type: "now" })} data-tip={lowSpace ? t("Not enough free space") : undefined}>
          <Icon name="download" size={15} /> {t("Start download")}
        </button>
      </footer>
    </WindowFrame>
  );
}
