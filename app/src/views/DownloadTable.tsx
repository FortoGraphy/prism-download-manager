import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Checkbox } from "../components/Controls";
import { ColumnFilterPopover } from "../components/ColumnFilterPopover";
import { IconButton } from "../components/IconButton";
import { openMenuAt } from "../components/MenuHost";
import { FileTile, ProgressBar } from "../components/Visuals";
import { Icon } from "../design/icons";
import { actions, patchSettings } from "../lib/actions";
import { activeFilterKeys, describeColumnFilter, hasColumnFilters, isColumnFilterActive } from "../lib/columnFilters";
import { COLUMNS, type ColumnDef, type ColumnKey, fitColumns, gridTemplate, minRowWidth, moveColumn, resizeEdge, resolveColumns } from "../lib/columns";
import { formatBytes, formatDate, formatDuration, formatSpeed } from "../lib/format";
import { t } from "../lib/i18n";
import { bytesLine, canPause, displayName, formatPct, metaLine, progressOf, statusView } from "../lib/present";
import { shortcutKey } from "../lib/platform";
import { clickSelect, dragSelect, type MoveKey, moveSelect } from "../lib/selection";
import { api } from "../lib/api";
import { archiveNote, archiveStatus, extractProblem } from "../lib/archive";
import { useApp, useCategoriesShown } from "../lib/store";
import { attempt, useUi } from "../lib/ui";
import { EmptyState } from "./EmptyState";
import { itemMenu } from "./itemMenu";
import { columnMenu } from "./TitleRow";
import { useVisibleIds } from "./useListing";
import { showInFolderLabel } from "../lib/platform";

const ROW = { comfortable: 44, compact: 30 } as const;

export function DownloadTable() {
  const ids = useVisibleIds();
  const visible = useApp((s) => s.settings?.appearance.visibleColumns);
  const columnFiltersEnabled = useApp((s) => s.settings?.appearance.columnFilters ?? true);
  const columnFilters = useUi((s) => s.columnFilters);
  const density = useApp((s) => s.settings?.appearance.density ?? "comfortable");
  const widths = useUi((s) => s.widths);
  const selection = useApp((s) => s.selection);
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
    count: ids.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowH,
    overscan: 10,
    getItemKey: (i) => ids[i],
  });
  useLayoutEffect(() => virt.measure(), [rowH, virt]);

  // Rows added after the first render play a short entrance animation (only those).
  const known = useRef<Set<string> | null>(null);
  const fresh = known.current ? new Set(ids.filter((id) => !known.current!.has(id))) : new Set<string>();
  useEffect(() => {
    known.current ??= new Set();
    ids.forEach((id) => known.current!.add(id));
  }, [ids]);

  const template = gridTemplate(cols, fit.widths);
  const minWidth = minRowWidth(cols, fit.widths);

  const onKeyDown = (e: React.KeyboardEvent) => {
    const st = useApp.getState();
    const keys: Record<string, MoveKey> = { ArrowUp: "up", ArrowDown: "down", Home: "home", End: "end", PageUp: "pageUp", PageDown: "pageDown" };
    const move = keys[e.key];
    if (move) {
      e.preventDefault();
      const page = Math.max(1, Math.floor((scrollRef.current?.clientHeight ?? 400) / rowH) - 1);
      const next = moveSelect(ids, { selection: st.selection, anchor: st.anchor }, move, e.shiftKey, page);
      st.select(next.selection, next.anchor);
      const focus = next.selection[next.selection.length - 1];
      if (focus) virt.scrollToIndex(ids.indexOf(focus), { align: "auto" });
      return;
    }
    const focus = st.selection[st.selection.length - 1];
    if (e.key === "Enter" && focus) actions.activate(focus);
    else if (e.key === " " && st.selection.length) actions.toggle(st.selection);
    else if ((e.ctrlKey || e.metaKey) && shortcutKey(e) === "c" && st.selection.length) void actions.copyLinks(st.selection);
    else if (e.key === "ContextMenu" && st.selection.length) {
      const row = scrollRef.current?.querySelector<HTMLElement>(`[data-row-id="${CSS.escape(focus)}"]`);
      const r = row?.getBoundingClientRect();
      openMenuAt({ x: (r?.left ?? 200) + 120, y: r?.bottom ?? 200 }, itemMenu(st.selection));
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
  const startDragSelect = (e: React.MouseEvent, base: string[]) => {
    const body = scrollRef.current;
    if (e.button !== 0 || e.shiftKey || !body || !ids.length) return;
    const order = ids;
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
      const next = dragSelect(order, base, from, to);
      useApp.getState().select(next.selection, next.anchor);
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

  const onRowMouseDown = (e: React.MouseEvent, id: string) => {
    if (e.button === 2 && selected.has(id)) return; // right-click keeps a multi-selection
    const st = useApp.getState();
    const ctrl = e.ctrlKey || e.metaKey;
    const before = st.selection;
    const next = clickSelect(ids, { selection: st.selection, anchor: st.anchor }, id, { ctrl, shift: e.shiftKey });
    st.select(next.selection, next.anchor);
    startDragSelect(e, ctrl ? before : []);
  };

  const onContextMenu = (e: React.MouseEvent, id: string) => {
    e.preventDefault();
    const st = useApp.getState();
    const target = st.selection.includes(id) ? st.selection : [id];
    if (!st.selection.includes(id)) st.select([id], id);
    openMenuAt({ x: e.clientX, y: e.clientY }, itemMenu(target));
  };

  return (
    <section className="table" style={{ ["--grid" as string]: template, ["--row-min" as string]: `${minWidth}px`, ["--row-h" as string]: `${rowH}px` }}>
      {columnFiltersEnabled && hasColumnFilters(columnFilters) && <ActiveFilterBar />}
      <div
        ref={scrollRef}
        className="table__body"
        role="grid"
        aria-label={t("Downloads")}
        aria-rowcount={ids.length}
        aria-multiselectable="true"
        tabIndex={0}
        onKeyDown={onKeyDown}
        onMouseDown={(e) => {
          if (e.target !== e.currentTarget && !(e.target as HTMLElement).classList.contains("table__inner")) return;
          const ctrl = e.ctrlKey || e.metaKey;
          const before = useApp.getState().selection;
          if (!ctrl) useApp.getState().select([]);
          startDragSelect(e, ctrl ? before : []);
        }}
      >
        <Header cols={cols} ids={ids} />
        <div className="table__inner" style={{ height: virt.getTotalSize() }}>
          {virt.getVirtualItems().map((v) => {
            const id = ids[v.index];
            return (
              <Row
                key={id}
                id={id}
                index={v.index}
                top={v.start}
                cols={cols}
                selected={selected.has(id)}
                fresh={fresh.has(id)}
                compact={density === "compact"}
                onMouseDown={onRowMouseDown}
                onContextMenu={onContextMenu}
              />
            );
          })}
        </div>
        {!ids.length && <EmptyState />}
      </div>
    </section>
  );
}

function ActiveFilterBar() {
  const filters = useUi((s) => s.columnFilters);
  const clearColumnFilter = useUi((s) => s.clearColumnFilter);
  const clearColumnFilters = useUi((s) => s.clearColumnFilters);
  const categories = useApp((s) => s.categories);
  const keys = activeFilterKeys(filters);
  if (!keys.length) return null;
  return (
    <div className="cfilter-bar" role="region" aria-label={t("Active filters")}>
      <Icon name="filter" size={13} className="cfilter-bar__icon" />
      {keys.map((key) => {
        const col = COLUMNS.find((c) => c.key === key);
        const label = col ? t(col.label) : key;
        const summary = describeColumnFilter(key, filters, categories);
        return (
          <span key={key} className="cfilter-chip">
            <span className="cfilter-chip__label">{label}:</span>
            <span className="cfilter-chip__val">{summary}</span>
            <button
              type="button"
              className="cfilter-chip__x"
              aria-label={t("Remove {column} filter", { column: label })}
              onClick={() => clearColumnFilter(key)}
            >
              <Icon name="close" size={11} strokeWidth={2.4} />
            </button>
          </span>
        );
      })}
      <button type="button" className="linkbtn cfilter-bar__clear" onClick={clearColumnFilters}>
        {t("Clear filters")}
      </button>
    </div>
  );
}

function Header({ cols, ids }: { cols: ColumnDef[]; ids: string[] }) {
  const sort = useApp((s) => s.sort);
  const columnFiltersEnabled = useApp((s) => s.settings?.appearance.columnFilters ?? true);
  const columnFilters = useUi((s) => s.columnFilters);
  const [openFilter, setOpenFilter] = useState<{ key: ColumnKey; anchor: HTMLElement } | null>(null);
  // How many of the listed downloads are selected, for the select-all box (#227).
  const picked = useApp((s) => {
    if (!s.selection.length) return 0;
    const sel = new Set(s.selection);
    return ids.reduce((n, id) => n + (sel.has(id) ? 1 : 0), 0);
  });
  const all = ids.length > 0 && picked === ids.length;
  // Dragging the edge after column `i` moves the edge between it and the next one.
  const startResize = (e: React.PointerEvent, i: number) => {
    e.preventDefault();
    e.stopPropagation();
    const row = (e.currentTarget as HTMLElement).closest(".thead")!;
    const shown = Array.from(row.querySelectorAll<HTMLElement>(".th[data-col]"), (c) => c.getBoundingClientRect().width);
    const ui = useUi.getState();
    // The stored widths move (their sum stays, so fitColumns neither hides nor brings back a
    // column mid-drag); the name, which flexes, counts with what it has on screen.
    const w = cols.map((c, j) => (c.key === "name" ? shown[j]! : Math.max(c.min, ui.widths[c.key] ?? c.width)));
    const x0 = e.clientX;
    // The handle sits on the column's end edge: in a right-to-left layout that's its left side.
    const dir = document.documentElement.dir === "rtl" ? -1 : 1;
    const move = (ev: PointerEvent) => ui.setWidths(resizeEdge(cols, i, w, (ev.clientX - x0) * dir));
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.classList.remove("is-resizing");
    };
    document.body.classList.add("is-resizing");
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  // Dragging a header moves its column (#224): `drop` is the column it would land on. The click
  // that ends a drag must not also sort, so it is swallowed once.
  const [drag, setDrag] = useState<{ from: ColumnKey; drop: ColumnKey } | null>(null);
  const dragged = useRef(false);
  const startReorder = (e: React.PointerEvent, col: ColumnDef) => {
    if (e.button !== 0) return;
    const row = e.currentTarget.parentElement!;
    const x0 = e.clientX;
    let state: { from: ColumnKey; drop: ColumnKey } | null = null;
    const move = (ev: PointerEvent) => {
      if (!state && Math.abs(ev.clientX - x0) < 6) return;
      let drop = col.key;
      for (const cell of Array.from(row.querySelectorAll<HTMLElement>(".th[data-col]"))) {
        const r = cell.getBoundingClientRect();
        if (ev.clientX >= r.left && ev.clientX < r.right) drop = cell.dataset.col as ColumnKey;
      }
      if (state?.drop === drop) return;
      if (!state) document.body.classList.add("is-reordering");
      state = { from: col.key, drop };
      setDrag(state);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
      document.body.classList.remove("is-reordering");
      setDrag(null);
      if (!state) return;
      dragged.current = true;
      setTimeout(() => (dragged.current = false), 0);
      if (state.drop === col.key) return;
      const visible = useApp.getState().settings?.appearance.visibleColumns ?? [];
      void patchSettings({ appearance: { visibleColumns: moveColumn(visible.length ? visible : cols.map((c) => c.key), col.key, state.drop) } });
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
  };
  return (
    <div
      className="thead cols"
      role="row"
      onContextMenu={(e) => {
        e.preventDefault();
        openMenuAt({ x: e.clientX, y: e.clientY }, columnMenu());
      }}
    >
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
      {cols.map((c, i) => {
        const active = c.sort && sort.key === c.sort;
        const filtered = columnFiltersEnabled && isColumnFilterActive(columnFilters, c.key);
        const filterOpen = openFilter?.key === c.key;
        return (
          <div
            key={c.key}
            role="columnheader"
            aria-sort={active ? (sort.dir === 1 ? "ascending" : "descending") : undefined}
            data-col={c.key}
            className={`th${c.align ? " num" : ""}${active ? " sorted" : ""}${c.sort ? " sortable" : ""}${filtered ? " th--filtered" : ""}${filterOpen ? " th--filter-open" : ""}${drag?.from === c.key ? " th--drag" : ""}${drag && drag.drop === c.key && drag.from !== c.key ? (cols.findIndex((x) => x.key === drag.from) < cols.findIndex((x) => x.key === c.key) ? " th--drop th--drop-after" : " th--drop") : ""}`}
            onPointerDown={(e) => startReorder(e, c)}
            onClick={() => !dragged.current && c.sort && useApp.getState().setSort(c.sort)}
          >
            <span className="th__label">{t(c.label)}</span>
            {active && <Icon name={sort.dir === 1 ? "chevron-up" : "chevron-down"} size={12} strokeWidth={2.2} />}
            {columnFiltersEnabled && (
              <button
                type="button"
                className={`th__filter${filtered ? " th__filter--active" : ""}`}
                aria-label={t("Filter {column}", { column: t(c.label) })}
                aria-haspopup="dialog"
                aria-expanded={filterOpen}
                onPointerDown={(e) => e.stopPropagation()}
                onClick={(e) => {
                  e.stopPropagation();
                  const anchor = e.currentTarget;
                  setOpenFilter((cur) => (cur?.key === c.key ? null : { key: c.key, anchor }));
                }}
              >
                <Icon name="filter" size={11} strokeWidth={2} />
              </button>
            )}
            {/* The last column's end is the list's own edge: it's resized from the edge before it. */}
            {i < cols.length - 1 && <span className="th__resize" onPointerDown={(e) => startResize(e, i)} onClick={(e) => e.stopPropagation()} aria-hidden="true" />}
          </div>
        );
      })}
      <div role="columnheader" aria-label={t("Actions")} />
      {columnFiltersEnabled && openFilter && (
        <ColumnFilterPopover
          column={openFilter.key}
          anchor={openFilter.anchor}
          onClose={() => {
            const anchor = openFilter.anchor;
            setOpenFilter(null);
            anchor?.focus({ preventScroll: true });
          }}
        />
      )}
    </div>
  );
}

interface RowProps {
  id: string;
  index: number;
  top: number;
  cols: ColumnDef[];
  selected: boolean;
  fresh: boolean;
  compact: boolean;
  onMouseDown: (e: React.MouseEvent, id: string) => void;
  onContextMenu: (e: React.MouseEvent, id: string) => void;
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

const Row = memo(function Row({ id, index, top, cols, selected, fresh, compact, onMouseDown, onContextMenu }: RowProps) {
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
  // What became of a finished archive (#339): a word under the name, as for a missing file.
  const note = status === "completed" ? archiveNote(item) : null;
  const archiveWord = archiveStatus(note);
  const missing = gone && status === "completed" && !note?.deleted;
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
                  {note && archiveWord && (
                    <span className={`name__archive name__archive--${note.state}`} data-tip={note.state === "extracted" ? note.folder : note.state === "failed" || note.state === "waiting" ? extractProblem(note.state === "waiting" ? "missingParts" : note.reason, note.detail) : undefined}>
                      {note.state === "needsPassword" ? (
                        <button type="button" className="link-btn" onMouseDown={(e) => e.stopPropagation()} onClick={() => useUi.getState().openDialog({ kind: "archivePassword", id })}>
                          {t("Enter password…")}
                        </button>
                      ) : (
                        archiveWord
                      )}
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
      className={`row cols${selected ? " is-selected" : ""}${fresh ? " row--new" : ""}`}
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
