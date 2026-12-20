import { useEffect, useMemo, useRef, useState } from "react";
import { Checkbox, TextField } from "../components/Controls";
import { RecentDirs } from "../components/RecentDirs";
import { SecondaryDownloadButton } from "../components/SecondaryDownloadButton";
import { FileTile } from "../components/Visuals";
import { WindowFrame } from "../components/WindowFrame";
import { Icon } from "../design/icons";
import { api } from "../lib/api";
import { fileExtension, formatBytes, hostOf } from "../lib/format";
import { t, tk, tr } from "../lib/i18n";
import { categoryIcon, displayName } from "../lib/present";
import { useApp, useCategoriesShown } from "../lib/store";
import type { BatchInfo, StartMode } from "../lib/types";
import { attempt } from "../lib/ui";
import { pickFolder, win } from "../lib/win";

/** The title the backend gives a batch of links from the clipboard; other titles (page titles) are shown as is. */
const CLIPBOARD_TITLE = tk("Links from clipboard");

/** Sizes the page didn't say are asked from the servers (#440): this many links at once… */
const SIZE_REQUESTS = 4;
/** …and for this many links at most, so a page with thousands doesn't flood a site. */
const SIZES_ASKED = 200;

/** Inline name editor: Enter or leaving the field keeps the name, Esc drops it. */
function RenameField({ initial, onDone }: { initial: string; onDone: (v?: string) => void }) {
  const [v, setV] = useState(initial);
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    // Focus with the name selected without its extension, as a file manager does.
    const el = ref.current;
    if (!el) return;
    el.focus();
    const ext = /(\.tar)?\.[^.]+$/i.exec(el.value);
    el.setSelectionRange(0, ext && ext.index > 0 ? ext.index : el.value.length);
  }, []);
  return (
    <input
      ref={ref}
      className="input batch__name"
      value={v}
      spellCheck={false}
      aria-label={t("File name")}
      onClick={(ev) => ev.stopPropagation()}
      onChange={(ev) => setV(ev.target.value)}
      onKeyDown={(ev) => {
        if (ev.key === "Enter") onDone(v);
        if (ev.key === "Escape") {
          ev.stopPropagation();
          onDone(undefined);
        }
      }}
      onBlur={() => onDone(v)}
    />
  );
}

export default function BatchWindow({ id }: { id: string }) {
  const [batch, setBatch] = useState<BatchInfo | null>(null);
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [cat, setCat] = useState("all");
  const [ext, setExt] = useState("");
  const [dir, setDir] = useState("");
  const [busy, setBusy] = useState(false);
  // Names typed for single links (#144), by address; `editing` is the row being renamed.
  const [names, setNames] = useState<Record<string, string>>({});
  const [editing, setEditing] = useState<string | null>(null);
  // Sizes found out after the window opened, by address; null: the server doesn't tell.
  const [sizes, setSizes] = useState<Record<string, number | null>>({});
  const categories = useApp((s) => s.categories);
  const showCats = useCategoriesShown();

  useEffect(() => {
    void api.getBatch(id).then((b) => {
      setBatch(b);
      if (b) setChecked(new Set(b.entries.map((e) => e.url)));
    });
  }, [id]);

  useEffect(() => {
    const left = (batch?.entries ?? []).filter((e) => e.size == null).slice(0, SIZES_ASKED);
    let closed = false;
    const ask = async () => {
      for (let e = left.shift(); e && !closed; e = left.shift()) {
        const { url } = e;
        const size = await api.batchLinkSize(id, url).catch(() => null);
        if (!closed) setSizes((s) => ({ ...s, [url]: size }));
      }
    };
    for (let i = 0; i < SIZE_REQUESTS; i++) void ask();
    return () => {
      closed = true;
    };
  }, [batch, id]);

  const entries = useMemo(() => (batch?.entries ?? []).map((e) => ({ ...e, size: e.size ?? sizes[e.url] ?? null })), [batch, sizes]);
  const byCat = useMemo(() => {
    const m: Record<string, number> = {};
    for (const e of entries) m[e.category || "other"] = (m[e.category || "other"] ?? 0) + 1;
    return m;
  }, [entries]);
  const exts = ext
    .split(/[\s,;]+/)
    .map((x) => x.replace(/^\./, "").toLowerCase())
    .filter(Boolean);
  const shown = entries.filter((e) => (cat === "all" || (e.category || "other") === cat) && (!exts.length || exts.includes(fileExtension(e.fileName || e.url))));
  const sel = entries.filter((e) => checked.has(e.url));
  const allShown = shown.length > 0 && shown.every((e) => checked.has(e.url));
  const setAll = (on: boolean) => {
    const n = new Set(checked);
    shown.forEach((e) => (on ? n.add(e.url) : n.delete(e.url)));
    setChecked(n);
  };
  const confirm = async (mode: StartMode) => {
    setBusy(true);
    const n = await attempt(api.confirmBatch({ id, urls: sel.map((e) => e.url), saveDir: dir || undefined, mode, names }), t("Could not add the downloads"));
    setBusy(false);
    if (n !== undefined) void win.close();
  };
  const cancel = () => {
    void api.cancelBatch(id);
    void win.close();
  };

  return (
    <WindowFrame kind="batch" title={batch?.title === CLIPBOARD_TITLE ? t(CLIPBOARD_TITLE) : (batch?.title ?? t("Download links"))} icon={<Icon name="batch" size={17} className="text-accent" />} onClose={cancel} minimizable className="batch">
      <div className="batch__head">
        <div className="chips">
          <button type="button" className={`chip${cat === "all" ? " on" : ""}`} onClick={() => setCat("all")}>
            {t("All")} <em>{entries.length}</em>
          </button>
          {categories
            .filter((c) => byCat[c.id])
            .map((c) => (
              <button key={c.id} type="button" className={`chip${cat === c.id ? " on" : ""}`} onClick={() => setCat(c.id)}>
                <Icon name={categoryIcon(c)} size={13} strokeWidth={2} /> {displayName(c.name)} <em>{byCat[c.id]}</em>
              </button>
            ))}
        </div>
        <TextField value={ext} onChange={setExt} label={t("Filter by extension")} icon="filter" placeholder={t("Extensions: zip pdf")} />
      </div>
      <div className={`gtable batch__table${showCats ? "" : " nocat"}`}>
        <div className="grow2 h">
          <Checkbox checked={allShown} indeterminate={!allShown && shown.some((e) => checked.has(e.url))} label={t("Select all shown")} onChange={(v) => setAll(v)} />
          <span />
          <span>{t("File")}</span>
          {showCats ? <span>{t("Category")}</span> : <span />}
          <span className="r">{t("Size")}</span>
        </div>
        <div className="gtable__rows">
          {shown.map((e) => {
            // The row and its checkbox both toggle (the checkbox stops its click from reaching the row).
            const toggle = () => {
              const n = new Set(checked);
              if (n.has(e.url)) n.delete(e.url);
              else n.add(e.url);
              setChecked(n);
            };
            return (
              <div key={e.url} className={`grow2${checked.has(e.url) ? "" : " is-off"}`} onClick={toggle}>
                <Checkbox checked={checked.has(e.url)} label={t("Select {name}", { name: e.fileName })} onChange={toggle} />
                <FileTile item={{ fileName: e.fileName || e.url, kind: "http", category: e.category, media: null }} size={26} />
                <span className="nm">
                  {editing === e.url ? (
                    <RenameField
                      initial={names[e.url] ?? e.fileName ?? ""}
                      onDone={(v) => {
                        if (v !== undefined) setNames({ ...names, [e.url]: v.trim() || (e.fileName ?? "") });
                        setEditing(null);
                      }}
                    />
                  ) : (
                    <b onDoubleClick={(ev) => { ev.stopPropagation(); setEditing(e.url); }}>{names[e.url] || e.fileName || e.url.split("/").pop()}</b>
                  )}
                  <small>{e.text ? `${e.text} · ` : ""}{hostOf(e.url)}</small>
                </span>
                {editing === e.url ? (
                  <span />
                ) : (
                  <button type="button" className="tb-btn batch__rename" aria-label={t("Rename {name}", { name: names[e.url] || e.fileName })} data-tip={t("Rename")} onClick={(ev) => { ev.stopPropagation(); setEditing(e.url); }}>
                    <Icon name="rename" size={14} />
                  </button>
                )}
                {showCats && <span className="dim">{displayName(categories.find((c) => c.id === e.category)?.name ?? "—")}</span>}
                <span className="r tnum">{formatBytes(e.size)}</span>
              </div>
            );
          })}
          {!shown.length && <p className="wempty">{batch ? t("No links match the filter.") : t("Loading…")}</p>}
        </div>
      </div>
      <div className="batch__save">
        <span className="field__label">{t("Save to")}</span>
        <div className="withbtn">
          <TextField value={dir} onChange={setDir} icon="folder" label={t("Save folder")} placeholder={t("Category folders (default)")} />
          <button type="button" className="btn" onClick={async () => setDir((await pickFolder(dir)) ?? dir)}>
            {t("Browse…")}
          </button>
          <RecentDirs current={dir} onPick={setDir} />
        </div>
      </div>
      <footer className="dialog__footer">
        <button type="button" className="btn btn--ghost btn--sm" onClick={() => setAll(true)}>
          {t("Select all")}
        </button>
        <button type="button" className="btn btn--ghost btn--sm" onClick={() => setAll(false)}>
          {t("Select none")}
        </button>
        <span className="spacer" />
        <span className="sumtext">
          {tr("{selected} of {total} · {size}", { selected: <b>{sel.length}</b>, total: entries.length, size: <b>{formatBytes(sel.reduce((s, e) => s + (e.size ?? 0), 0))}</b> })}
        </span>
        <SecondaryDownloadButton disabled={!sel.length || busy} onStart={confirm} shortLater />
        <button type="button" className="btn btn--primary" disabled={!sel.length || busy} onClick={() => confirm({ type: "now" })}>
          <Icon name="download" size={15} /> {t("Download {number}", { number: sel.length })}
        </button>
      </footer>
    </WindowFrame>
  );
}
