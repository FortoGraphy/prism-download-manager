import { useEffect, useRef, useState } from "react";
import { Checkbox, Segmented, Select, TextArea, TextField } from "../components/Controls";
import { RecentDirs } from "../components/RecentDirs";
import { LogoMark } from "../components/LogoMark";
import { openMenuAt } from "../components/MenuHost";
import { SecondaryDownloadButton } from "../components/SecondaryDownloadButton";
import { FileTile } from "../components/Visuals";
import { WindowFrame } from "../components/WindowFrame";
import { ZipContents } from "../components/ZipContents";
import { Icon } from "../design/icons";
import { actions } from "../lib/actions";
import { api, onCoreEvent } from "../lib/api";
import { formatBytes, hostOf } from "../lib/format";
import { t } from "../lib/i18n";
import { folderFor, fullPath, ownFolderName } from "../lib/paths";
import { showInFolderLabel } from "../lib/platform";
import { categoryIcon, displayName, statusView } from "../lib/present";
import { mayOpen, opensByDefault } from "../lib/openTypes";
import { useApp, useCategoriesShown } from "../lib/store";
import type { CaptureInfo, PostAction, StartMode } from "../lib/types";
import { attempt } from "../lib/ui";
import { WHEN_DONE } from "../lib/whenDone";
import { copyText, pickFolder, win } from "../lib/win";

const ZIP_TYPES = new Set(["application/zip", "application/x-zip-compressed", "application/x-zip"]);

/** A ZIP over HTTP(S): its list of files can be read before downloading it. */
const isZip = (c: CaptureInfo) => c.kind === "http" && (/\.zip$/i.test(c.fileName) || ZIP_TYPES.has((c.mime ?? "").split(";")[0].trim().toLowerCase()));

/** Whether "Remember this folder" was ticked last time (#456: it came back unticked every time). */
const REMEMBER_KEY = "prism.capture.remember";
const remembered = () => {
  try {
    return localStorage.getItem(REMEMBER_KEY) === "1";
  } catch {
    return false;
  }
};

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
  const [remember, setRemember] = useState(remembered);
  // "Put it in its own folder" (#223): Downloads/Example/Example.zip.
  const [ownFolder, setOwnFolder] = useState(false);
  // "Open when finished" (#391): as Settings › Downloads says for the type, until ticked here.
  const [openChoice, setOpenChoice] = useState<boolean | null>(null);
  // "When everything finishes" (#467): the same choice as in the status bar, made once the download
  // starts. `null` = not touched here.
  const armed = useApp((s) => s.whenDone);
  const [doneChoice, setDoneChoice] = useState<PostAction["type"] | null>(null);
  const whenDone = WHEN_DONE.find((a) => a.type === (doneChoice ?? armed)) ?? WHEN_DONE[0];
  const downloads = useApp((s) => s.settings?.downloads);
  const [more, setMore] = useState(true);
  const [free, setFree] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const touched = useRef({ name: false, dir: false, category: false });
  const categories = useApp((s) => s.categories);
  const showCats = useCategoriesShown();
  // The same address already in the list (#221): point to it before a second copy starts.
  const already = useApp((s) => (cap?.already ? s.items[cap.already] : undefined));

  const apply = (c: CaptureInfo) => {
    setCap(c);
    if (!touched.current.name) setName(c.fileName);
    if (!touched.current.category) setCategory(c.category);
    if (!touched.current.dir) setDir(c.saveDir);
    setDesc((d) => d || c.description);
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
    if (!dir) return;
    const timer = window.setTimeout(() => void api.freeSpace(dir).then(setFree, () => setFree(null)), 250);
    return () => window.clearTimeout(timer);
  }, [dir]);

  const close = () => void win.close();
  const cancel = () => {
    void api.cancelCapture(id);
    close();
  };
  const confirm = async (mode: StartMode) => {
    if (!cap) return;
    setBusy(true);
    // Before the download: a small file could be done before the choice got there.
    const before = armed;
    const change = mode.type === "now" && doneChoice != null && doneChoice !== before;
    if (change) await api.setWhenDone({ type: doneChoice } as PostAction).catch(() => {});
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
        openWhenFinished: openChoice ?? undefined,
      }),
      t("Could not add the download"),
    );
    setBusy(false);
    if (item) close();
    else if (change) void api.setWhenDone({ type: before } as PostAction).catch(() => {});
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
    <WindowFrame kind="capture" title={t("Download file")} icon={<LogoMark size={18} glass="indigo" />} onClose={cancel} enterConfirms className="capture">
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
            <TextField value={user} onChange={setUser} label={t("User name")} placeholder={t("User name")} icon="user" onEnter={() => void api.reprobeCapture(id, user, pass)} />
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
              <Checkbox checked={remember} onChange={(on) => {
                  setRemember(on);
                  try {
                    localStorage.setItem(REMEMBER_KEY, on ? "1" : "0");
                  } catch {
                    // Kept for this window only.
                  }
                }}>
                {t("Remember this folder for {category}", { category: displayName(categories.find((c) => c.id === category)?.name ?? "") || t("this category") })}
              </Checkbox>
            )}
            <Checkbox checked={ownFolder} onChange={setOwnFolder}>
              <span data-tip={dir.trim() ? fullPath(fullPath(dir.trim(), ownFolderName(name.trim() || cap?.fileName || "")), name.trim() || cap?.fileName || "") : undefined}>{t("Put it in its own folder")}</span>
            </Checkbox>
            {mayOpen(name.trim() || cap?.fileName || "") && (
              <Checkbox checked={openChoice ?? opensByDefault(name.trim() || cap?.fileName || "", downloads)} onChange={setOpenChoice}>
                {t("Open when finished")}
              </Checkbox>
            )}
          </span>
          <button type="button" className="disclose" aria-expanded={more} onClick={() => setMore(!more)}>
            <Icon name={more ? "chevron-down" : "chevron-right"} size={12} strokeWidth={2.2} /> {t("Description")}
          </button>
        </div>
        {more && <TextArea value={desc} onChange={setDesc} label={t("Description")} placeholder={t("Optional note shown in the list")} />}
      </div>

      <footer className="dialog__footer">
        <SecondaryDownloadButton disabled={!cap || busy} onStart={confirm} />
        <button
          type="button"
          className="btn btn--ghost btn--icon"
          aria-label={t("When everything finishes")}
          aria-pressed={whenDone.type !== "none"}
          aria-haspopup="menu"
          data-tip={whenDone.type === "none" ? t("When everything finishes") : `${t("When everything finishes")}: ${t(whenDone.label)}`}
          disabled={!cap || busy}
          onClick={(e) =>
            openMenuAt(e.currentTarget, [
              { heading: t("When everything finishes") },
              ...WHEN_DONE.map((a) => ({ label: t(a.label), checked: whenDone.type === a.type, onSelect: () => setDoneChoice(a.type) })),
            ])
          }
        >
          <Icon name={whenDone.type === "none" ? "power" : whenDone.icon} size={15} />
        </button>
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
