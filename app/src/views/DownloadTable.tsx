import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { Checkbox } from "../components/Controls";
import { IconButton } from "../components/IconButton";
import { openMenuAt } from "../components/MenuHost";
import { FileTile, ProgressBar } from "../components/Visuals";
import { Icon } from "../design/icons";
import { actions } from "../lib/actions";
import { type ColumnDef, fitColumns, gridTemplate, minRowWidth, resolveColumns } from "../lib/columns";
import { formatBytes, formatDate, formatDuration, formatSpeed, hostOf } from "../lib/format";
import { buildRows, type ListRow, rowItems, rowSelected, rowSelection } from "../lib/groups";
import { t } from "../lib/i18n";
import { bytesLine, canPause, canResume, displayName, formatPct, metaLine, progressOf, statusLook, statusView } from "../lib/present";
import { shortcutKey } from "../lib/platform";
import { clickSelect, dragSelect, type MoveKey, moveSelect, type SelectionState } from "../lib/selection";
import { api } from "../lib/api";
import { type AppState, useApp, useCategoriesShown } from "../lib/store";
import type { CustomGroup, Status } from "../lib/types";
import { attempt, useUi } from "../lib/ui";
import { EmptyState } from "./EmptyState";
import { groupMenu, itemMenu } from "./itemMenu";
import { useVisibleIds } from "./useListing";
import { showInFolderLabel } from "../lib/platform";

const ROW = { comfortable: 44, compact: 30 } as const;

type GroupRowData = Extract<ListRow, { kind: "group" }>;

const NO_GROUPS: CustomGroup[] = [];
const NO_NAMES: string[] = [];

/** The list's rows: one per download, with groups (`lib/groups.ts`) when they're on. */
function useRows(ids: string[]): ListRow[] {
  const similar = useApp((s) => s.settings?.appearance.groupSimilar ?? false);
  const custom = useApp((s) => s.settings?.appearance.customGroups ?? NO_GROUPS);
  const openGroups = useUi((s) => s.openGroups);
  const grouping = similar || custom.length > 0;
  // Only the names matter for grouping: the 4 Hz progress doesn't rebuild the rows.
  const names = useApp(useShallow((s) => (grouping ? ids.map((id) => s.items[id]?.fileName ?? "") : NO_NAMES)));
  return useMemo(() => {
    const nameOf = new Map(ids.map((id, i) => [id, names[i] ?? ""]));
    return buildRows(ids, (id) => nameOf.get(id) ?? "", { similar, custom, open: new Set(openGroups) });
  }, [ids, names, similar, custom, openGroups]);
}

export function DownloadTable() {
  const ids = useVisibleIds();
  const rows = useRows(ids);
  const keys = useMemo(() => rows.map((r) => r.key), [rows]);
  const rowByKey = useMemo(() => new Map(rows.map((r) => [r.key, r])), [rows]);
  const visible = useApp((s) => s.settings?.appearance.visibleColumns);
  const density = useApp((s) => s.settings?.appearance.density ?? "comfortable");
  const widths = useUi((s) => s.widths);
  const selection = useApp((s) => s.selection);
  // The row the keyboard is on: a group's row stands for all of its downloads, so the selection
  // alone can't tell it from the last of them.
  const focusRef = useRef<string | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  // The list's width: the columns fit it, so it never scrolls sideways.
  const [avail, setAvail] = useState(0);
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const measure = () => setAvail(el.clientWidth);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const fit = useMemo(() => fitColumns(resolveColumns(visible), widths, avail), [visible, widths, avail]);
  const cols = fit.cols;
  const selected = useMemo(() => new Set(selection), [selection]);
  const rowH = ROW[density];

  const virt = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowH,
    overscan: 10,
    getItemKey: (i) => keys[i],
  });
  useLayoutEffect(() => virt.measure(), [rowH, virt]);

  // Rows added after the first render play a short entrance animation (only those); so does a
  // group's row when a new download joins it.
  const known = useRef<Set<string> | null>(null);
  const fresh = new Set<string>();
  if (known.current) {
    for (const r of rows) {
      if (!known.current.has(r.key) || (r.kind === "group" && r.ids.some((id) => !known.current!.has(id)))) fresh.add(r.key);
    }
  }
  useEffect(() => {
    known.current ??= new Set();
    ids.forEach((id) => known.current!.add(id));
    keys.forEach((k) => known.current!.add(k));
  }, [ids, keys]);

  const template = gridTemplate(cols, fit.widths);
  const minWidth = minRowWidth(cols, fit.widths);

  // The selection logic (lib/selection.ts) works on rows; the store keeps the downloads they
  // stand for. With `keep` (Ctrl), selected downloads no row shows (in a closed group that isn't
  // all selected) stay selected.
  const selectRows = (next: SelectionState, keep = false) => {
    const st = useApp.getState();
    let picked = rowItems(rows, next.selection);
    if (keep) {
      const shown = new Set(rowItems(rows, rowSelection(rows, st.selection)));
      const now = new Set(picked);
      picked = [...st.selection.filter((id) => !shown.has(id) && !now.has(id)), ...picked];
    }
    focusRef.current = next.selection[next.selection.length - 1] ?? null;
    st.select(picked, next.anchor);
  };
  const focusedGroup = (): GroupRowData | null => {
    const row = focusRef.current ? rowByKey.get(focusRef.current) : undefined;
    return row?.kind === "group" && rowSelected(row, new Set(useApp.getState().selection)) ? row : null;
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const st = useApp.getState();
    const moves: Record<string, MoveKey> = { ArrowUp: "up", ArrowDown: "down", Home: "home", End: "end", PageUp: "pageUp", PageDown: "pageDown" };
    const move = moves[e.key];
    if (move) {
      e.preventDefault();
      const page = Math.max(1, Math.floor((scrollRef.current?.clientHeight ?? 400) / rowH) - 1);
      const next = moveSelect(keys, { selection: rowSelection(rows, st.selection, focusRef.current), anchor: st.anchor }, move, e.shiftKey, page);
      selectRows(next);
      const focus = next.selection[next.selection.length - 1];
      if (focus) virt.scrollToIndex(keys.indexOf(focus), { align: "auto" });
      return;
    }
    const group = focusedGroup();
    // A group's row opens with → (or Enter) and closes with ←, like a tree.
    if (group && (e.key === "ArrowRight" || e.key === "ArrowLeft" || e.key === "Enter")) {
      const rtl = document.documentElement.dir === "rtl";
      const open = e.key === "Enter" ? !group.open : (e.key === "ArrowRight") !== rtl;
      if (open !== group.open) useUi.getState().toggleGroup(group.key);
      e.preventDefault();
      return;
    }
    const focus = st.selection[st.selection.length - 1];
    if (e.key === "Enter" && focus) actions.activate(focus);
    else if (e.key === " " && st.selection.length) actions.toggle(st.selection);
    else if ((e.ctrlKey || e.metaKey) && shortcutKey(e) === "c" && st.selection.length) void actions.copyLinks(st.selection);
    else if (e.key === "ContextMenu" && st.selection.length) {
      const key = group?.key ?? focusRef.current ?? focus;
      const row = scrollRef.current?.querySelector<HTMLElement>(`[data-row-id="${CSS.escape(key)}"]`);
      const r = row?.getBoundingClientRect();
      openMenuAt({ x: (r?.left ?? 200) + 120, y: r?.bottom ?? 200 }, group ? groupMenu(group, st.selection) : itemMenu(st.selection));
    } else return;
    e.preventDefault();
  };

  // Holding the mouse button and moving across the rows selects them (#208): from the row
  // pressed (or the list's end, pressed below it) to the row under the pointer; with Ctrl it adds
  // to the selection. It starts only once the pointer reaches another row, so clicks stay clicks;
  // near the list's top or bottom edge the list scrolls along.
  const rowAt = (clientY: number) => {
    const inner = scrollRef.current?.querySelector<HTMLElement>(".table__inner");
    if (!inner) return -1;
    return Math.floor((clientY - inner.getBoundingClientRect().top) / rowH);
  };
  /** `base`: the rows selected before (with Ctrl), the dragged ones are added to them. */
  const startDragSelect = (e: React.MouseEvent, base: string[]) => {
    const body = scrollRef.current;
    if (e.button !== 0 || e.shiftKey || !body || !keys.length) return;
    const order = keys;
    const from = Math.max(0, Math.min(order.length - 1, rowAt(e.clientY)));
    let y = e.clientY;
    let dragging = false;
    let frame = 0;
    const update = () => {
      const to = rowAt(y);
      if (!dragging && Math.max(0, Math.min(order.length - 1, to)) === from) return;
      if (!dragging) {
        dragging = true;
        document.body.classList.add("is-drag-selecting");
      }
      selectRows(dragSelect(order, base, from, to), base.length > 0);
    };
    const edgeScroll = () => {
      frame = 0;
      if (!dragging) return;
      const r = body.getBoundingClientRect();
      const head = body.querySelector<HTMLElement>(".thead")?.offsetHeight ?? 0;
      const top = r.top + head;
      const delta = y < top + 24 ? -Math.min(24, top + 24 - y) : y > r.bottom - 24 ? Math.min(24, y - (r.bottom - 24)) : 0;
      if (!delta) return;
      body.scrollTop += delta;
      update();
      frame = requestAnimationFrame(edgeScroll);
    };
    const move = (ev: MouseEvent) => {
      y = ev.clientY;
      update();
      if (dragging && !frame) frame = requestAnimationFrame(edgeScroll);
    };
    const up = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
      if (frame) cancelAnimationFrame(frame);
      document.body.classList.remove("is-drag-selecting");
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  };

  const onRowMouseDown = (e: React.MouseEvent, key: string) => {
    const row = rowByKey.get(key);
    if (!row) return;
    if (e.button === 2 && rowSelected(row, selected)) return; // right-click keeps a multi-selection
    const st = useApp.getState();
    const ctrl = e.ctrlKey || e.metaKey;
    const before = rowSelection(rows, st.selection);
    if (row.kind === "group" && ctrl && !e.shiftKey) {
      // Ctrl+click puts the whole group in or out of the selection.
      const members = new Set(row.ids);
      const rest = st.selection.filter((id) => !members.has(id));
      st.select(rowSelected(row, selected) ? rest : [...rest, ...row.ids], key);
      focusRef.current = key;
    } else {
      selectRows(clickSelect(keys, { selection: before, anchor: st.anchor }, key, { ctrl, shift: e.shiftKey }), ctrl);
    }
    startDragSelect(e, ctrl ? rowSelection(rows, useApp.getState().selection) : []);
  };

  const onContextMenu = (e: React.MouseEvent, key: string) => {
    e.preventDefault();
    const row = rowByKey.get(key);
    if (!row) return;
    const st = useApp.getState();
    const on = rowSelected(row, new Set(st.selection));
    const target = on ? st.selection : rowItems(rows, [key]);
    if (!on) st.select(target, key);
    focusRef.current = key;
    openMenuAt({ x: e.clientX, y: e.clientY }, row.kind === "group" ? groupMenu(row, target) : itemMenu(target));
  };

  return (
    <section className="table" style={{ ["--grid" as string]: template, ["--row-min" as string]: `${minWidth}px`, ["--row-h" as string]: `${rowH}px` }}>
      <div
        ref={scrollRef}
        className="table__body"
        role="grid"
        aria-label={t("Downloads")}
        aria-rowcount={rows.length}
        aria-multiselectable="true"
        tabIndex={0}
        onKeyDown={onKeyDown}
        onMouseDown={(e) => {
          if (e.target !== e.currentTarget && !(e.target as HTMLElement).classList.contains("table__inner")) return;
          const ctrl = e.ctrlKey || e.metaKey;
          const before = rowSelection(rows, useApp.getState().selection);
          if (!ctrl) useApp.getState().select([]);
          startDragSelect(e, ctrl ? before : []);
        }}
      >
        <Header cols={cols} ids={ids} />
        <div className="table__inner" style={{ height: virt.getTotalSize() }}>
          {virt.getVirtualItems().map((v) => {
            const row = rows[v.index];
            const common = {
              index: v.index,
              top: v.start,
              cols,
              selected: rowSelected(row, selected),
              fresh: fresh.has(row.key),
              compact: density === "compact",
              onMouseDown: onRowMouseDown,
              onContextMenu,
            };
            return row.kind === "group" ? <GroupRow key={row.key} row={row} {...common} /> : <Row key={row.key} id={row.id} member={!!row.group} {...common} />;
          })}
        </div>
        {!ids.length && <EmptyState />}
      </div>
    </section>
  );
}

function Header({ cols, ids }: { cols: ColumnDef[]; ids: string[] }) {
  const sort = useApp((s) => s.sort);
  // How many of the listed downloads are selected, for the select-all box (#227).
  const picked = useApp((s) => {
    if (!s.selection.length) return 0;
    const sel = new Set(s.selection);
    return ids.reduce((n, id) => n + (sel.has(id) ? 1 : 0), 0);
  });
  const all = ids.length > 0 && picked === ids.length;
  const startResize = (e: React.PointerEvent, col: ColumnDef) => {
    e.preventDefault();
    e.stopPropagation();
    const cell = (e.currentTarget as HTMLElement).parentElement!;
    const startW = cell.getBoundingClientRect().width;
    const x0 = e.clientX;
    // The handle sits on the column's end edge: in a right-to-left layout that's its left side.
    const dir = document.documentElement.dir === "rtl" ? -1 : 1;
    const move = (ev: PointerEvent) => useUi.getState().setWidth(col.key, Math.max(col.min, startW + (ev.clientX - x0) * dir));
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.classList.remove("is-resizing");
    };
    document.body.classList.add("is-resizing");
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  return (
    <div className="thead cols" role="row">
      {/* Selects (or unselects) everything the list shows, like Ctrl+A (#227). */}
      <div role="columnheader" aria-label={t("Selection")} className={`chk chk--all${picked ? " chk--some" : ""}`} onMouseDown={(e) => e.stopPropagation()}>
        {ids.length > 0 && (
          <Checkbox
            checked={all}
            indeterminate={picked > 0 && !all}
            label={all ? t("Select none") : t("Select all")}
            onChange={() => useApp.getState().select(all ? [] : ids)}
          />
        )}
      </div>
      {cols.map((c) => {
        const active = c.sort && sort.key === c.sort;
        return (
          <div
            key={c.key}
            role="columnheader"
            aria-sort={active ? (sort.dir === 1 ? "ascending" : "descending") : undefined}
            className={`th${c.align ? " num" : ""}${active ? " sorted" : ""}${c.sort ? " sortable" : ""}`}
            onClick={() => c.sort && useApp.getState().setSort(c.sort)}
          >
            <span className="th__label">{t(c.label)}</span>
            {active && <Icon name={sort.dir === 1 ? "chevron-up" : "chevron-down"} size={12} strokeWidth={2.2} />}
            {c.key !== "name" && <span className="th__resize" onPointerDown={(e) => startResize(e, c)} onClick={(e) => e.stopPropagation()} aria-hidden="true" />}
          </div>
        );
      })}
      <div role="columnheader" aria-label={t("Actions")} />
    </div>
  );
}

interface RowBaseProps {
  index: number;
  top: number;
  cols: ColumnDef[];
  selected: boolean;
  fresh: boolean;
  compact: boolean;
  /** Called with the row's key: a download's id, or a group's key. */
  onMouseDown: (e: React.MouseEvent, key: string) => void;
  onContextMenu: (e: React.MouseEvent, key: string) => void;
}

interface RowProps extends RowBaseProps {
  id: string;
  /** Shown under its group's row, a step in. */
  member?: boolean;
}

// A finished file drags out of the list by its icon (#245), into a chat, an e-mail, a folder or
// a video editor; when its row is selected, every selected finished file goes along. The rest of
// the row still selects by dragging (#208). Not on Linux yet.
const CAN_DRAG_OUT = typeof navigator !== "undefined" && !/Linux/i.test(navigator.userAgent);

function dragOutProps(id: string) {
  const plain = (e: React.MouseEvent) => !(e.ctrlKey || e.metaKey || e.shiftKey);
  return {
    draggable: true,
    onDragStart: (e: React.DragEvent) => {
      e.preventDefault();
      const st = useApp.getState();
      const pick = st.selection.includes(id) ? st.selection : [id];
      const files = pick.filter((x) => st.items[x]?.status === "completed" && !st.missing[x]);
      void attempt(api.startFilesDrag(files.length ? files : [id]), t("Could not drag the file"));
    },
    // Pressing the icon keeps a selection it belongs to (to drag all of it) and doesn't start
    // selecting by dragging; with Ctrl or Shift it's a click on the row.
    onMouseDown: (e: React.MouseEvent) => {
      if (e.button !== 0 || !plain(e)) return;
      e.stopPropagation();
      const st = useApp.getState();
      if (!st.selection.includes(id)) st.select([id], id);
    },
    // Let go without dragging: just this row, as a click on the row would.
    onClick: (e: React.MouseEvent) => {
      const st = useApp.getState();
      if (plain(e) && (st.selection.length !== 1 || st.selection[0] !== id)) st.select([id], id);
    },
  };
}

const Row = memo(function Row({ id, member, index, top, cols, selected, fresh, compact, onMouseDown, onContextMenu }: RowProps) {
  const item = useApp((s) => s.items[id]);
  const progress = useApp((s) => s.progress[id]);
  const categories = useApp((s) => s.categories);
  const showCats = useCategoriesShown();
  const gone = useApp((s) => !!s.missing[id]);
  if (!item) return null;
  const sv = statusView(item, progress);
  const p = progressOf(item, progress);
  const statusShown = cols.some((c) => c.key === "status");
  const status = progress?.status ?? item.status;
  const live = status === "downloading";
  // Finished, but the file is no longer where it was saved (#225): a quiet word under the name
  // (a dot on the file's icon in compact rows); the status stays Completed.
  const missing = gone && status === "completed";
  const dragOut = CAN_DRAG_OUT && status === "completed" && !gone;

  const cell = (c: ColumnDef) => {
    switch (c.key) {
      case "name":
        return (
          <div className="namecell" key="name">
            <span
              className={`row-lead${missing && compact ? " row-lead--missing" : ""}${dragOut ? " is-draggable" : ""}`}
              data-tip={missing && compact ? t("Moved or deleted since it was downloaded.") : undefined}
              {...(dragOut ? dragOutProps(id) : {})}
            >
              <FileTile item={item} size={compact ? 20 : 28} thumbWidth={compact ? 28 : 44} />
            </span>
            <div className="name">
              <div className="name__t" title={item.fileName}>
                {item.pinned && <Icon name="lock-closed" size={12} className="name__pin" title={t("Kept in list")} />}
                {item.fileName}
              </div>
              {!compact && (
                <div className="name__m">
                  {missing && (
                    <span className="name__missing" data-tip={t("Moved or deleted since it was downloaded.")}>
                      {t("File missing")}
                      {" · "}
                    </span>
                  )}
                  {metaLine(item, showCats ? categories : [])}
                </div>
              )}
            </div>
          </div>
        );
      case "size":
        return (
          <div className="num" key="size">
            {formatBytes(p.total ?? item.size)}
          </div>
        );
      case "status":
        return (
          <div key="status" className={`st st--${sv.tone}`} data-tip={sv.detail !== sv.label ? sv.detail : undefined}>
            <Icon name={sv.icon} size={13} strokeWidth={2} />
            <span>{status === "failed" || status === "processing" ? sv.detail : sv.label}</span>
          </div>
        );
      case "progress": {
        const left = !statusShown && !live ? (
          <span className={`st st--${sv.tone}`}>
            <Icon name={sv.icon} size={12} strokeWidth={2} />
            <span>{status === "paused" && p.pct != null ? t("Paused · {percent}", { percent: formatPct(p.pct) }) : sv.detail}</span>
          </span>
        ) : (
          <b className={live ? undefined : "muted"}>{formatPct(p.pct)}</b>
        );
        return (
          <div className="prog" key="progress">
            <div className="prog__top">
              {left}
              {!compact && <span>{bytesLine(item, progress)}</span>}
            </div>
            <ProgressBar value={status === "processing" ? null : p.fraction} state={sv.bar} label={t("{name} progress", { name: item.fileName })} />
          </div>
        );
      }
      case "speed":
        return (
          <div className="num" key="speed">
            {progress?.speed ? formatSpeed(progress.speed) : <span className="muted">—</span>}
          </div>
        );
      case "eta":
        return (
          <div className="num" key="eta">
            {progress?.etaSecs != null && live ? formatDuration(progress.etaSecs) : <span className="muted">—</span>}
          </div>
        );
      case "lastTry":
        return (
          <div className="num muted cell-date" key="lastTry">
            {formatDate(item.lastTryAt)}
          </div>
        );
      case "added":
        return (
          <div className="num muted cell-date" key="added">
            {formatDate(item.addedAt)}
          </div>
        );
      case "saveDir":
        return (
          <div className="muted ellipsis t-mono path" key="saveDir" title={item.saveDir}>
            {item.saveDir}
          </div>
        );
      case "category":
        return (
          <div className="muted ellipsis" key="category">
            {displayName(categories.find((x) => x.id === item.category)?.name ?? item.category)}
          </div>
        );
      case "description":
        return (
          <div className="muted ellipsis" key="description" title={item.description}>
            {item.description}
          </div>
        );
    }
  };

  return (
    <div
      className={`row cols${member ? " row--member" : ""}${selected ? " is-selected" : ""}${fresh ? " row--new" : ""}`}
      role="row"
      aria-rowindex={index + 1}
      aria-selected={selected}
      data-row-id={id}
      style={{ transform: `translateY(${top}px)` }}
      onMouseDown={(e) => onMouseDown(e, id)}
      onDoubleClick={() => actions.activate(id)}
      onContextMenu={(e) => onContextMenu(e, id)}
    >
      {/* The row selects on mouse-down; the checkbox toggles on click. Without stopping the
          mouse-down here a click would select the row and then immediately unselect it. */}
      <div className="chk" onMouseDown={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
        <Checkbox
          checked={selected}
          label={t("Select {name}", { name: item.fileName })}
          onChange={() => {
            const st = useApp.getState();
            st.select(selected ? st.selection.filter((s) => s !== id) : [...st.selection, id], id);
          }}
        />
      </div>
      {cols.map(cell)}
      <div className="more">
        <button
          type="button"
          className="more__btn"
          aria-label={t("More actions")}
          onMouseDown={(e) => e.stopPropagation()}
          onClick={(e) => {
            const st = useApp.getState();
            const target = st.selection.includes(id) ? st.selection : [id];
            openMenuAt(e.currentTarget, itemMenu(target));
          }}
        >
          <Icon name="more" size={16} />
        </button>
      </div>
      <div className="row-actions" onMouseDown={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
        {item.status === "completed" ? (
          <IconButton icon="open-file" label={t("Open")} size={16} onClick={() => actions.open(id)} />
        ) : canPause(status) ? (
          <IconButton icon="pause" label={t("Pause")} size={16} onClick={() => actions.pause([id])} />
        ) : (
          <IconButton icon="resume" label={t("Resume")} size={16} onClick={() => actions.resume([id])} />
        )}
        <IconButton icon="folder-open" label={showInFolderLabel()} size={16} onClick={() => actions.reveal(id)} />
        <IconButton icon="link" label={t("Copy link")} size={16} onClick={() => void actions.copyLinks([id])} />
      </div>
    </div>
  );
});

// ---- group rows -----------------------------------------------------------------------------

/** The status a group shows: the first of these any of its downloads has. */
const GROUP_STATUS: Status[] = ["downloading", "connecting", "processing", "retrying", "queued", "paused", "failed", "idle", "completed"];

/** A group's downloads summed up, as plain values (the row re-renders only when one changes). */
function groupSummary(ids: string[], s: AppState) {
  const counts = new Map<Status, number>();
  let size = 0;
  let sizeKnown = true;
  let done = 0;
  let speed = 0;
  let eta: number | null = null;
  let added = 0;
  let lastTry = 0;
  let dir: string | null | undefined;
  let category: string | null | undefined;
  let host: string | undefined;
  let count = 0;
  for (const id of ids) {
    const item = s.items[id];
    if (!item) continue;
    count++;
    const progress = s.progress[id];
    const status = progress?.status ?? item.status;
    counts.set(status, (counts.get(status) ?? 0) + 1);
    const p = progressOf(item, progress);
    if (p.total != null) size += p.total;
    else sizeKnown = false;
    done += status === "completed" ? (p.total ?? p.done) : p.done;
    speed += progress?.speed ?? 0;
    if (status === "downloading" && progress?.etaSecs != null) eta = Math.max(eta ?? 0, progress.etaSecs);
    added = Math.max(added, item.addedAt);
    lastTry = Math.max(lastTry, item.lastTryAt ?? 0);
    dir = dir === undefined || dir === item.saveDir ? item.saveDir : null;
    category = category === undefined || category === item.category ? item.category : null;
    const h = item.media?.site || hostOf(item.finalUrl || item.url) || "";
    host = host === undefined || host === h ? h : "";
  }
  const status = GROUP_STATUS.find((x) => counts.has(x)) ?? "idle";
  return {
    count,
    size,
    sizeKnown,
    done,
    status,
    statusCount: counts.get(status) ?? 0,
    completed: counts.get("completed") ?? 0,
    // "Completed 18 · Failed 7", for the status's tooltip.
    breakdown: GROUP_STATUS.filter((x) => counts.has(x))
      .map((x) => `${statusLook(x).label} ${counts.get(x)}`)
      .join(" · "),
    speed,
    eta,
    added,
    lastTry: lastTry || null,
    dir: dir ?? null,
    category: category ?? null,
    host: host ?? "",
    pausable: [...counts.keys()].some(canPause),
    resumable: [...counts.keys()].some((x) => canResume(x) || x === "queued"),
  };
}

const GroupRow = memo(function GroupRow({ row, index, top, cols, selected, fresh, compact, onMouseDown, onContextMenu }: RowBaseProps & { row: GroupRowData }) {
  const sum = useApp(useShallow((s) => groupSummary(row.ids, s)));
  const first = useApp((s) => s.items[row.ids[0]]);
  const categories = useApp((s) => s.categories);
  const look = statusLook(sum.status);
  const all = sum.count > 0 && sum.statusCount === sum.count;
  const live = sum.status === "downloading";
  // Bytes when every size is known, else how many are done.
  const pct = sum.completed === sum.count ? 100 : sum.sizeKnown && sum.size > 0 ? Math.min(100, (sum.done / sum.size) * 100) : (sum.completed / Math.max(1, sum.count)) * 100;
  const statusShown = cols.some((c) => c.key === "status");
  const toggle = () => useUi.getState().toggleGroup(row.key);
  const label = (
    <>
      <Icon name={look.icon} size={13} strokeWidth={2} />
      <span>
        {look.label}
        {!all && <span className="group-of"> · {`${sum.statusCount}/${sum.count}`}</span>}
      </span>
    </>
  );
  const target = () => {
    const st = useApp.getState();
    return selected ? st.selection : row.ids;
  };

  const cell = (c: ColumnDef) => {
    switch (c.key) {
      case "name":
        return (
          <div className="namecell" key="name">
            <button
              type="button"
              className="group-toggle"
              aria-expanded={row.open}
              aria-label={row.open ? t("Collapse") : t("Expand")}
              onMouseDown={(e) => e.stopPropagation()}
              onDoubleClick={(e) => e.stopPropagation()}
              onClick={toggle}
            >
              <Icon name="chevron-right" size={14} strokeWidth={2.2} />
            </button>
            <span className="row-lead group-lead">{first && <FileTile item={first} size={compact ? 20 : 28} thumbWidth={compact ? 28 : 44} />}</span>
            <div className="name">
              <div className="name__t group-title" title={row.name}>
                {row.custom && <Icon name="tag" size={12} className="name__pin" />}
                <span className="group-title__text">{row.name}</span>
                <span className="group-count tnum">{sum.count}</span>
              </div>
              {!compact && (
                <div className="name__m">
                  {t("{count} files", { count: sum.count })}
                  {sum.host && ` · ${sum.host}`}
                </div>
              )}
            </div>
          </div>
        );
      case "size":
        return (
          <div className="num" key="size">
            {sum.size > 0 ? formatBytes(sum.size) : <span className="muted">—</span>}
          </div>
        );
      case "status":
        return (
          <div key="status" className={`st st--${look.tone}`} data-tip={all ? undefined : sum.breakdown}>
            {label}
          </div>
        );
      case "progress":
        return (
          <div className="prog" key="progress">
            <div className="prog__top">
              {!statusShown && !live ? (
                <span className={`st st--${look.tone}`} data-tip={all ? undefined : sum.breakdown}>
                  {label}
                </span>
              ) : (
                <b className={live ? undefined : "muted"}>{formatPct(pct)}</b>
              )}
              {!compact && <span>{sum.completed === sum.count || !sum.sizeKnown ? formatBytes(sum.size || sum.done) : `${formatBytes(sum.done)} / ${formatBytes(sum.size)}`}</span>}
            </div>
            <ProgressBar value={pct / 100} state={look.bar} label={t("{name} progress", { name: row.name })} />
          </div>
        );
      case "speed":
        return (
          <div className="num" key="speed">
            {sum.speed ? formatSpeed(sum.speed) : <span className="muted">—</span>}
          </div>
        );
      case "eta":
        return (
          <div className="num" key="eta">
            {sum.eta != null && live ? formatDuration(sum.eta) : <span className="muted">—</span>}
          </div>
        );
      case "lastTry":
        return (
          <div className="num muted cell-date" key="lastTry">
            {formatDate(sum.lastTry)}
          </div>
        );
      case "added":
        return (
          <div className="num muted cell-date" key="added">
            {formatDate(sum.added)}
          </div>
        );
      case "saveDir":
        return (
          <div className="muted ellipsis t-mono path" key="saveDir" title={sum.dir ?? undefined}>
            {sum.dir ?? "—"}
          </div>
        );
      case "category":
        return (
          <div className="muted ellipsis" key="category">
            {sum.category ? displayName(categories.find((x) => x.id === sum.category)?.name ?? sum.category) : "—"}
          </div>
        );
      case "description":
        return <div key="description" />;
    }
  };

  return (
    <div
      className={`row cols row--group${row.open ? " is-open" : ""}${selected ? " is-selected" : ""}${fresh ? " row--new" : ""}`}
      role="row"
      aria-rowindex={index + 1}
      aria-selected={selected}
      aria-expanded={row.open}
      data-row-id={row.key}
      style={{ transform: `translateY(${top}px)` }}
      onMouseDown={(e) => onMouseDown(e, row.key)}
      onDoubleClick={toggle}
      onContextMenu={(e) => onContextMenu(e, row.key)}
    >
      <div className="chk" onMouseDown={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
        <Checkbox
          checked={selected}
          label={t("Select {name}", { name: row.name })}
          onChange={() => {
            const st = useApp.getState();
            const members = new Set(row.ids);
            const rest = st.selection.filter((s) => !members.has(s));
            st.select(selected ? rest : [...rest, ...row.ids], row.key);
          }}
        />
      </div>
      {cols.map(cell)}
      <div className="more">
        <button
          type="button"
          className="more__btn"
          aria-label={t("More actions")}
          onMouseDown={(e) => e.stopPropagation()}
          onClick={(e) => openMenuAt(e.currentTarget, groupMenu(row, target()))}
        >
          <Icon name="more" size={16} />
        </button>
      </div>
      <div className="row-actions" onMouseDown={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
        {sum.pausable ? (
          <IconButton icon="pause" label={t("Pause")} size={16} onClick={() => actions.pause(row.ids)} />
        ) : sum.resumable ? (
          <IconButton icon="resume" label={t("Resume")} size={16} onClick={() => actions.resume(row.ids)} />
        ) : null}
        <IconButton icon="folder-open" label={showInFolderLabel()} size={16} onClick={() => actions.reveal(row.ids[0])} />
        <IconButton icon="link" label={t("Copy links")} size={16} onClick={() => void actions.copyLinks(row.ids)} />
      </div>
    </div>
  );
});
