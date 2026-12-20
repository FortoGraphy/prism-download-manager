import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../design/icons";
import {
  type ColumnFilters,
  DATE_PRESET_OPTIONS,
  type DateFilter,
  type DescriptionMode,
  ETA_OPTIONS,
  isColumnFilterActive,
  PROGRESS_OPTIONS,
  SIZE_OPTIONS,
  SPEED_OPTIONS,
  STATUS_FILTER_OPTIONS,
} from "../lib/columnFilters";
import { COLUMNS, type ColumnKey } from "../lib/columns";
import { t } from "../lib/i18n";
import { displayName } from "../lib/present";
import { useApp } from "../lib/store";
import { useUi } from "../lib/ui";
import { Checkbox, Segmented } from "./Controls";
import { DatePicker } from "./DatePicker";

/**
 * Portaled popover for filtering a single column of the download table.
 * Matches Prism's floating menus (`glass-strong blur-sm anim-pop-in`) and plays nicely
 * with nested Jalali `DatePicker` popovers (`.jcal`).
 */
export function ColumnFilterPopover({
  column,
  anchor,
  onClose,
}: {
  column: ColumnKey;
  anchor: HTMLElement;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const filters = useUi((s) => s.columnFilters);
  const setColumnFilter = useUi((s) => s.setColumnFilter);
  const clearColumnFilter = useUi((s) => s.clearColumnFilter);
  const items = useApp((s) => s.items);
  const categories = useApp((s) => s.categories);
  const colDef = COLUMNS.find((c) => c.key === column);
  const active = isColumnFilterActive(filters, column);

  const [pos, setPos] = useState(() => {
    const r = anchor.getBoundingClientRect();
    return { x: r.left, y: r.bottom + 6, ready: false };
  });

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ar = anchor.getBoundingClientRect();
    const pr = el.getBoundingClientRect();
    let x = document.documentElement.dir === "rtl" ? ar.right - pr.width : ar.left;
    let y = ar.bottom + 6;
    if (x + pr.width > window.innerWidth - 6) x = window.innerWidth - pr.width - 6;
    if (x < 6) x = 6;
    if (y + pr.height > window.innerHeight - 6) y = Math.max(6, ar.top - pr.height - 6);
    setPos({ x, y, ready: true });
  }, [anchor, column]);

  useEffect(() => {
    if (!pos.ready) return;
    const el = ref.current;
    const focusable = el?.querySelector<HTMLElement>("input, button:not([disabled])");
    focusable?.focus({ preventScroll: true });
  }, [pos.ready]);

  useEffect(() => {
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Element | null;
      if (!target) return;
      if (ref.current?.contains(target) || anchor.contains(target)) return;
      if (target.closest?.(".jcal")) return;
      onClose();
    };
    const onScroll = (e: Event) => {
      const target = e.target as Element | null;
      if (target instanceof Node && (ref.current?.contains(target) || target.closest?.(".jcal"))) return;
      onClose();
    };
    const size = { w: window.innerWidth, h: window.innerHeight };
    const onResize = () => (window.innerWidth !== size.w || window.innerHeight !== size.h) && onClose();
    document.addEventListener("mousedown", onPointerDown);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onResize);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onResize);
    };
  }, [anchor, onClose]);

  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      e.preventDefault();
      onClose();
    }
  };

  const toggleInList = <T extends string>(current: readonly T[] | undefined, value: T): T[] | undefined => {
    const list = current ?? [];
    const next = list.includes(value) ? list.filter((x) => x !== value) : [...list, value];
    return next.length ? next : undefined;
  };

  const folders = useMemo(() => {
    if (column !== "saveDir") return [];
    const counts = new Map<string, number>();
    for (const item of Object.values(items)) {
      if (item.saveDir) counts.set(item.saveDir, (counts.get(item.saveDir) ?? 0) + 1);
    }
    return [...counts.entries()].sort((a, b) => a[0].localeCompare(b[0]));
  }, [column, items]);

  const setDate = (key: "added" | "lastTry", patch: Partial<DateFilter>) => {
    const cur = filters[key] ?? {};
    const next: DateFilter = { ...cur, ...patch };
    if (patch.preset) {
      delete next.from;
      delete next.to;
    } else if (patch.from !== undefined || patch.to !== undefined) {
      delete next.preset;
    }
    setColumnFilter(key, next.preset || next.from || next.to ? next : undefined);
  };

  const renderBody = () => {
    switch (column) {
      case "name":
        return (
          <div className="cfilter__section">
            <label className="input cfilter__input">
              <Icon name="search" size={14} />
              <input
                type="text"
                aria-label={t("Filter by name or extension")}
                placeholder={t("e.g. .zip or report")}
                value={filters.name ?? ""}
                onChange={(e) => setColumnFilter("name", e.target.value || undefined)}
              />
              {filters.name && (
                <button type="button" className="cfilter__x" aria-label={t("Clear")} onClick={() => clearColumnFilter("name")}>
                  <Icon name="close" size={12} />
                </button>
              )}
            </label>
          </div>
        );

      case "size":
        return (
          <div className="cfilter__list">
            {SIZE_OPTIONS.map((o) => {
              const checked = !!filters.size?.includes(o.value);
              return (
                <Checkbox key={o.value} checked={checked} onChange={() => setColumnFilter("size", toggleInList(filters.size, o.value))}>
                  {t(o.label)}
                </Checkbox>
              );
            })}
          </div>
        );

      case "status":
        return (
          <div className="cfilter__list">
            {STATUS_FILTER_OPTIONS.map((o) => {
              const checked = !!filters.status?.includes(o.value);
              return (
                <Checkbox key={o.value} checked={checked} onChange={() => setColumnFilter("status", toggleInList(filters.status, o.value))}>
                  {t(o.label)}
                </Checkbox>
              );
            })}
          </div>
        );

      case "progress":
        return (
          <div className="cfilter__list">
            {PROGRESS_OPTIONS.map((o) => {
              const checked = !!filters.progress?.includes(o.value);
              return (
                <Checkbox key={o.value} checked={checked} onChange={() => setColumnFilter("progress", toggleInList(filters.progress, o.value))}>
                  {t(o.label)}
                </Checkbox>
              );
            })}
          </div>
        );

      case "speed":
        return (
          <div className="cfilter__list">
            {SPEED_OPTIONS.map((o) => {
              const checked = !!filters.speed?.includes(o.value);
              return (
                <Checkbox key={o.value} checked={checked} onChange={() => setColumnFilter("speed", toggleInList(filters.speed, o.value))}>
                  {t(o.label)}
                </Checkbox>
              );
            })}
          </div>
        );

      case "eta":
        return (
          <div className="cfilter__list">
            {ETA_OPTIONS.map((o) => {
              const checked = !!filters.eta?.includes(o.value);
              return (
                <Checkbox key={o.value} checked={checked} onChange={() => setColumnFilter("eta", toggleInList(filters.eta, o.value))}>
                  {t(o.label)}
                </Checkbox>
              );
            })}
          </div>
        );

      case "added":
      case "lastTry": {
        const df = filters[column] ?? {};
        return (
          <div className="cfilter__section">
            <div className="cfilter__presets">
              {DATE_PRESET_OPTIONS.map((o) => {
                const on = df.preset === o.value;
                return (
                  <button
                    key={o.value}
                    type="button"
                    className={`chip${on ? " on" : ""}`}
                    aria-pressed={on}
                    onClick={() => setDate(column, { preset: on ? undefined : o.value })}
                  >
                    {t(o.label)}
                  </button>
                );
              })}
            </div>
            <div className="cfilter__dates">
              <div className="cfilter__drow">
                <span>{t("From")}</span>
                <DatePicker label={t("From")} value={df.from ?? null} onChange={(from) => setDate(column, { from: from ?? undefined })} />
              </div>
              <div className="cfilter__drow">
                <span>{t("To")}</span>
                <DatePicker label={t("To")} value={df.to ?? null} onChange={(to) => setDate(column, { to: to ?? undefined })} />
              </div>
            </div>
          </div>
        );
      }

      case "saveDir":
        return (
          <div className="cfilter__list cfilter__list--scroll">
            {folders.length === 0 ? (
              <div className="cfilter__empty">{t("No folders yet")}</div>
            ) : (
              folders.map(([dir, count]) => {
                const checked = !!filters.saveDir?.includes(dir);
                return (
                  <Checkbox key={dir} checked={checked} onChange={() => setColumnFilter("saveDir", toggleInList(filters.saveDir, dir))}>
                    <span className="cfilter__dir" title={dir}>
                      <span className="cfilter__dir-name" dir="ltr">
                        {dir}
                      </span>
                      <em className="tnum">{count}</em>
                    </span>
                  </Checkbox>
                );
              })
            )}
          </div>
        );

      case "category":
        return (
          <div className="cfilter__list">
            {categories.map((cat) => {
              const checked = !!filters.category?.includes(cat.id);
              return (
                <Checkbox key={cat.id} checked={checked} onChange={() => setColumnFilter("category", toggleInList(filters.category, cat.id))}>
                  {displayName(cat.name)}
                </Checkbox>
              );
            })}
          </div>
        );

      case "description": {
        const d = filters.description ?? {};
        const mode: DescriptionMode = d.mode ?? "any";
        return (
          <div className="cfilter__section">
            <Segmented<DescriptionMode>
              size="sm"
              label={t("Description")}
              value={mode}
              onChange={(nextMode) => {
                const next: ColumnFilters["description"] = { ...d, mode: nextMode === "any" ? undefined : nextMode };
                if (nextMode === "empty") delete next.text;
                setColumnFilter("description", next.mode || next.text?.trim() ? next : undefined);
              }}
              options={[
                { value: "any", label: t("All") },
                { value: "nonempty", label: t("Has description") },
                { value: "empty", label: t("No description") },
              ]}
            />
            {mode !== "empty" && (
              <label className="input cfilter__input">
                <Icon name="search" size={14} />
                <input
                  type="text"
                  aria-label={t("Filter by description")}
                  placeholder={t("Contains text")}
                  value={d.text ?? ""}
                  onChange={(e) => {
                    const text = e.target.value;
                    setColumnFilter("description", text.trim() || d.mode ? { ...d, text: text || undefined } : undefined);
                  }}
                />
                {d.text && (
                  <button
                    type="button"
                    className="cfilter__x"
                    aria-label={t("Clear")}
                    onClick={() => setColumnFilter("description", d.mode ? { mode: d.mode } : undefined)}
                  >
                    <Icon name="close" size={12} />
                  </button>
                )}
              </label>
            )}
          </div>
        );
      }
    }
  };

  return createPortal(
    <div
      ref={ref}
      role="dialog"
      aria-label={colDef ? t("Filter {column}", { column: t(colDef.label) }) : t("Filter")}
      tabIndex={-1}
      onKeyDown={onKeyDown}
      className="cfilter glass-strong blur-sm anim-pop-in"
      style={{ left: pos.x, top: pos.y, visibility: pos.ready ? "visible" : "hidden" }}
    >
      <div className="cfilter__head">
        <span>{colDef ? t("Filter {column}", { column: t(colDef.label) }) : t("Filter")}</span>
        <button type="button" className="cfilter__x" aria-label={t("Close")} onClick={onClose}>
          <Icon name="close" size={13} />
        </button>
      </div>
      {renderBody()}
      <div className="cfilter__foot">
        <button type="button" className="btn btn--ghost btn--sm" disabled={!active} onClick={() => clearColumnFilter(column)}>
          {t("Clear")}
        </button>
        <span className="spacer" />
        <button type="button" className="btn btn--sm btn--primary" onClick={onClose}>
          {t("Done")}
        </button>
      </div>
    </div>,
    document.body,
  );
}
