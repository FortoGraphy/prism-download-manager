import { useEffect, useMemo, useRef, useState } from "react";
import { Checkbox, Select, TextField } from "../components/Controls";
import { RecentDirs } from "../components/RecentDirs";
import { openMenuAt } from "../components/MenuHost";
import { WindowFrame } from "../components/WindowFrame";
import { Icon } from "../design/icons";
import { api, type TorrentMeta, type TorrentSource } from "../lib/api";
import { formatBytes } from "../lib/format";
import { t } from "../lib/i18n";
import { folderFor } from "../lib/paths";
import { categoryForFiles, categoryIcon, displayName, fileVisual } from "../lib/present";
import { useApp, useCategoriesShown } from "../lib/store";
import { buildTree, nodeState, type TreeNode } from "../lib/tree";
import type { StartMode } from "../lib/types";
import { attempt } from "../lib/ui";
import { pickFolder, win } from "../lib/win";

/** "Add torrent": the torrent's files, where they go and when they start, laid out like the Download File window. */
export default function TorrentWindow({ source }: { source: string }) {
  const categories = useApp((s) => s.categories);
  const showCats = useCategoriesShown();
  const queues = useApp((s) => s.queues);
  const [src, setSrc] = useState<TorrentSource | null>(null);
  const [meta, setMeta] = useState<TorrentMeta | null>(null);
  const [error, setError] = useState("");
  const [sel, setSel] = useState<Set<number>>(new Set());
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [category, setCategory] = useState("other");
  const [dir, setDir] = useState(() => folderFor("other", useApp.getState().settings?.downloads.defaultDir ?? ""));
  const [free, setFree] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  // What a download rule chose (#220): its name, and the queue the torrent goes to.
  const [rule, setRule] = useState<{ name: string; queueId: string | null } | null>(null);
  const dirTouched = useRef(false);
  const ruleQueue = queues.find((q) => q.id === rule?.queueId);

  useEffect(() => {
    void (async () => {
      try {
        const s: TorrentSource = /^(magnet:|https?:)/i.test(source) ? { type: "url", value: source } : await api.readTorrentFile(source);
        setSrc(s);
        const m = await api.inspectTorrent(s);
        setMeta(m);
        setSel(new Set(m.files.map((f) => f.index)));
        setOpen(new Set(buildTree(m.files).children.filter((c) => c.children.length).slice(0, 3).map((c) => c.path)));
        const p = await api.placement({ url: s.type === "url" ? s.value : `torrent:${m.name}`, fileName: m.name, size: m.totalSize, category: categoryForFiles(m.files, useApp.getState().categories) });
        setCategory(p.category);
        if (!dirTouched.current) setDir(p.saveDir);
        if (p.rule) setRule({ name: p.rule, queueId: p.queueId });
      } catch (e) {
        setError(e instanceof Error ? e.message : String(e));
      }
    })();
  }, [source]);

  useEffect(() => {
    if (!dir) return;
    const timer = window.setTimeout(() => void api.freeSpace(dir).then(setFree, () => setFree(null)), 250);
    return () => window.clearTimeout(timer);
  }, [dir]);

  const tree = useMemo(() => (meta ? buildTree(meta.files) : null), [meta]);
  const size = meta?.files.filter((f) => sel.has(f.index)).reduce((s, f) => s + f.size, 0) ?? 0;
  const lowSpace = free != null && size > free;
  const ready = !!meta && sel.size > 0 && !busy;

  const toggle = (node: TreeNode) => {
    const n = new Set(sel);
    const st = nodeState(node, sel);
    node.files.forEach((i) => (st === "all" ? n.delete(i) : n.add(i)));
    setSel(n);
  };

  const add = async (mode: StartMode) => {
    if (!src || !meta) return;
    setBusy(true);
    const all = sel.size === meta.files.length;
    const item = await attempt(
      api.addTorrent({ source: src, name: meta.name, size, onlyFiles: all ? null : [...sel].sort((a, b) => a - b), saveDir: dir || undefined, category, mode }),
      t("Could not add the torrent"),
    );
    setBusy(false);
    if (item) void win.close();
  };

  const row = (node: TreeNode, depth: number): React.ReactNode => {
    const folder = node.children.length > 0;
    const isOpen = open.has(node.path);
    const st = nodeState(node, sel);
    return (
      <div key={node.path}>
        <div className="trow" style={{ paddingInlineStart: 10 + depth * 18 }}>
          {folder ? (
            <button
              type="button"
              className="trow__twist"
              aria-label={isOpen ? t("Collapse") : t("Expand")}
              aria-expanded={isOpen}
              onClick={() => {
                const n = new Set(open);
                if (isOpen) n.delete(node.path);
                else n.add(node.path);
                setOpen(n);
              }}
            >
              <Icon name={isOpen ? "chevron-down" : "chevron-right"} size={13} strokeWidth={2.2} />
            </button>
          ) : (
            <span className="trow__twist" />
          )}
          <Checkbox checked={st === "all"} indeterminate={st === "some"} label={t("Include {name}", { name: node.name })} onChange={() => toggle(node)} />
          <Icon name={folder ? "folder" : fileVisual({ fileName: node.name, kind: "http", category: "" }).icon} size={15} className="text-tertiary" />
          <span className="ellipsis">{node.name}</span>
          <span className="tnum text-tertiary">{formatBytes(node.size)}</span>
        </div>
        {folder && isOpen && node.children.map((c) => row(c, depth + 1))}
      </div>
    );
  };

  return (
    <WindowFrame kind="torrent" title={t("Add torrent")} icon={<Icon name="magnet" size={17} className="text-accent" />} className="torrent">
      <div className="wbody">
        <div className="filecard">
          <span className="file-tile" style={{ ["--tint" as string]: "var(--type-archive)", width: 44, height: 44 }}>
            <Icon name="torrent" size={24} />
          </span>
          <div className="grow">
            <b className="fname-static">{meta?.name ?? (error ? t("Couldn’t read the torrent") : t("Reading metadata…"))}</b>
            <div className="tags">
              {meta ? (
                <>
                  <span className="badge">{t("{count} files", { count: meta.files.length })}</span>
                  <span className="badge t-mono" data-tip={t("Info hash")}>
                    {meta.infoHash.slice(0, 12)}…
                  </span>
                </>
              ) : error ? (
                <span className="badge badge--danger">{error}</span>
              ) : (
                <span className="badge badge--accent">
                  <Icon name="retry" size={11} strokeWidth={2.2} className="anim-spin" /> {t("Fetching from peers…")}
                </span>
              )}
            </div>
          </div>
          <div className="big tnum">
            {formatBytes(size || meta?.totalSize)}
            <small className={lowSpace ? "text-danger" : undefined}>
              {meta && sel.size < meta.files.length ? t("of {size}", { size: formatBytes(meta.totalSize) }) : free != null ? t("{size} free", { size: formatBytes(free) }) : ""}
            </small>
          </div>
        </div>

        <div className="tree-head">
          <span className="field__label">{t("Files")}</span>
          {meta && <span className="t-small text-tertiary">{t("{count} of {total} selected", { count: sel.size, total: meta.files.length })}</span>}
          <span className="spacer" />
          <button type="button" className="btn btn--ghost btn--sm" disabled={!meta} onClick={() => meta && setSel(new Set(meta.files.map((f) => f.index)))}>
            {t("Select all")}
          </button>
          <button type="button" className="btn btn--ghost btn--sm" disabled={!meta} onClick={() => setSel(new Set())}>
            {t("None")}
          </button>
        </div>
        <div className="tree" role="tree" aria-label={t("Files")}>
          {tree?.children.map((c) => row(c, 0))}
        </div>

        <div className={`row-save${showCats ? "" : " nocat"}`}>
          <div className="field">
            <span className="field__label">{t("Save to")}</span>
            <div className="withbtn">
              <TextField
                value={dir}
                onChange={(v) => {
                  dirTouched.current = true;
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
                    dirTouched.current = true;
                    setDir(p);
                  }
                }}
              >
                {t("Browse…")}
              </button>
              <RecentDirs
                current={dir}
                onPick={(d) => {
                  dirTouched.current = true;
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
                  setCategory(v);
                  if (!dirTouched.current) setDir(folderFor(v, dir));
                }}
                options={categories.map((c) => ({ value: c.id, label: displayName(c.name), icon: categoryIcon(c) }))}
              />
            </div>
          )}
        </div>
        {rule && (
          <span className="field__hint">
            <Icon name="bolt" size={12} /> {t("Chosen by the rule “{rule}”", { rule: rule.name })}
          </span>
        )}
      </div>

      <footer className="dialog__footer">
        <div className="split">
          <button type="button" className="btn" disabled={!ready} onClick={() => add({ type: "later" })}>
            <Icon name="status-scheduled" size={15} /> {t("Download later")}
          </button>
          <button
            type="button"
            className="btn"
            aria-label={t("More start options")}
            disabled={!ready}
            onClick={(e) =>
              openMenuAt(e.currentTarget, [
                ...(ruleQueue ? [{ label: t("Start download"), icon: "download" as const, onSelect: () => void add({ type: "now" }) }] : []),
                { label: t("Download later"), icon: "status-scheduled", onSelect: () => void add({ type: "later" }) },
                { label: t("Add to queue"), icon: "queue", submenu: queues.map((q) => ({ label: displayName(q.name), icon: q.running ? "start-queue" : "queue", onSelect: () => void add({ type: "queue", queueId: q.id }) })) },
              ])
            }
          >
            <Icon name="chevron-down" size={13} strokeWidth={2.2} />
          </button>
        </div>
        <span className="spacer" />
        <button type="button" className="btn btn--ghost" onClick={() => void win.close()}>
          {t("Cancel")}
        </button>
        <button
          type="button"
          className="btn btn--primary"
          disabled={!ready || lowSpace}
          onClick={() => add(ruleQueue ? { type: "queue", queueId: ruleQueue.id } : { type: "now" })}
          data-tip={lowSpace ? t("Not enough free space") : undefined}
        >
          <Icon name={ruleQueue ? "queue" : "download"} size={15} /> {ruleQueue ? t("Add to {queue}", { queue: displayName(ruleQueue.name) }) : t("Start download")}
        </button>
      </footer>
    </WindowFrame>
  );
}
