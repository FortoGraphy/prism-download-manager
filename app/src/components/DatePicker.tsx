import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../design/icons";
import { isJalaliCalendar, t } from "../lib/i18n";
import {
  dateToJalali,
  formatJalaliNamed,
  formatJalaliNumeric,
  gregorianToJalali,
  type JalaliDate,
  JALALI_MONTHS,
  JALALI_WEEKDAYS,
  JALALI_WEEKDAYS_SHORT,
  jalaliMonthLength,
  jalaliToGregorian,
  jalaliWeekday,
  MAX_GREGORIAN_YEAR,
  MAX_JALALI_YEAR,
  MIN_GREGORIAN_YEAR,
  MIN_JALALI_YEAR,
  parseIsoDate,
  toIsoDate,
} from "../lib/jalali";

/**
 * Date picker bound to a canonical ISO Gregorian date (`YYYY-MM-DD`).
 * Uses the native `<input type="date">` in Gregorian mode, and a Solar Hijri (Jalali)
 * calendar popover when Persian + Jalali calendar is active.
 */
export function DatePicker({
  value,
  onChange,
  label,
}: {
  value: string | null | undefined;
  onChange: (iso: string | null) => void;
  label: string;
}) {
  if (!isJalaliCalendar()) {
    return (
      <label className="input date">
        <Icon name="calendar" size={15} />
        <input type="date" aria-label={label} value={value ?? ""} onChange={(e) => onChange(e.target.value || null)} />
      </label>
    );
  }
  return <JalaliDatePicker value={value ?? null} onChange={onChange} label={label} />;
}

function JalaliDatePicker({
  value,
  onChange,
  label,
}: {
  value: string | null;
  onChange: (iso: string | null) => void;
  label: string;
}) {
  const [open, setOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const parsed = value ? parseIsoDate(value) : null;
  const selected = parsed ? gregorianToJalali(parsed.gy, parsed.gm, parsed.gd) : null;
  const today = dateToJalali(new Date());
  const display = selected ? formatJalaliNumeric(selected) : "—";

  // Closing hands focus back to the button, so the dialog's Tab order carries on from there.
  const close = () => {
    setOpen(false);
    triggerRef.current?.focus({ preventScroll: true });
  };

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className="input date date--jalali"
        aria-label={label}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown" && !open) {
            e.preventDefault();
            setOpen(true);
          }
        }}
      >
        <Icon name="calendar" size={15} />
        <span className="input__value tnum" dir="ltr">
          {display}
        </span>
      </button>
      {open && triggerRef.current && (
        <JalaliCalendarPopover
          anchor={triggerRef.current}
          selected={selected}
          today={today}
          onSelect={(jy, jm, jd) => {
            const g = jalaliToGregorian(jy, jm, jd);
            onChange(toIsoDate(g.gy, g.gm, g.gd));
            close();
          }}
          onClose={close}
        />
      )}
    </>
  );
}

/** `j` moved by `days` days (negative = back), kept inside the years the picker offers. */
function addDays(j: JalaliDate, days: number): JalaliDate {
  const g = jalaliToGregorian(j.jy, j.jm, j.jd);
  const date = new Date(g.gy, g.gm - 1, g.gd + days);
  // Past what the converter takes, it would throw.
  if (date.getFullYear() < MIN_GREGORIAN_YEAR || date.getFullYear() > MAX_GREGORIAN_YEAR) return j;
  const next = dateToJalali(date);
  return next.jy < MIN_JALALI_YEAR || next.jy > MAX_JALALI_YEAR ? j : next;
}

/** `j` moved by whole months, the day kept (or cut to the new month's last day). */
function addMonths(j: JalaliDate, months: number): JalaliDate {
  const index = j.jy * 12 + (j.jm - 1) + months;
  const jy = Math.floor(index / 12);
  if (jy < MIN_JALALI_YEAR || jy > MAX_JALALI_YEAR) return j;
  const jm = (index % 12) + 1;
  return { jy, jm, jd: Math.min(j.jd, jalaliMonthLength(jy, jm)) };
}

const FOCUSABLE = 'button:not([disabled]):not([tabindex="-1"])';

function JalaliCalendarPopover({
  anchor,
  selected,
  today,
  onSelect,
  onClose,
}: {
  anchor: HTMLElement;
  selected: JalaliDate | null;
  today: JalaliDate;
  onSelect: (jy: number, jm: number, jd: number) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  // The day the keyboard is on; the month shown follows it. Only this day is in the Tab order.
  const [cursor, setCursor] = useState<JalaliDate>(selected ?? today);
  const wantFocus = useRef(true);
  const [pos, setPos] = useState(() => {
    const r = anchor.getBoundingClientRect();
    return { x: r.left, y: r.bottom + 4, ready: false };
  });

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ar = anchor.getBoundingClientRect();
    const pr = el.getBoundingClientRect();
    let x = document.documentElement.dir === "rtl" ? ar.right - pr.width : ar.left;
    let y = ar.bottom + 4;
    if (x + pr.width > window.innerWidth - 6) x = window.innerWidth - pr.width - 6;
    if (x < 6) x = 6;
    if (y + pr.height > window.innerHeight - 6) y = Math.max(6, ar.top - pr.height - 4);
    setPos({ x, y, ready: true });
  }, [anchor]);

  // Take focus once the calendar is visible, and follow the keyboard from day to day.
  useEffect(() => {
    if (!pos.ready || !wantFocus.current) return;
    wantFocus.current = false;
    ref.current?.querySelector<HTMLElement>(`[data-day="${cursor.jd}"]`)?.focus({ preventScroll: true });
  }, [pos.ready, cursor]);

  useEffect(() => {
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (ref.current?.contains(target) || anchor.contains(target)) return;
      onClose();
    };
    // Like menus: fixed in place, so it would float away from its button when the page under it
    // scrolls or the window changes size. Scrolling inside the calendar itself is fine.
    const onScroll = (e: Event) => {
      if (!(e.target instanceof Node && ref.current?.contains(e.target))) onClose();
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

  const moveCursor = (next: JalaliDate) => {
    wantFocus.current = true;
    setCursor(next);
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    // The calendar lives outside the dialog's DOM but inside its React tree: keep its keys (Esc,
    // Tab) from reaching the dialog, which would close itself or pull focus back into the form.
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === "Tab") {
      const nodes = [...(ref.current?.querySelectorAll<HTMLElement>(FOCUSABLE) ?? [])];
      if (!nodes.length) return;
      const at = nodes.indexOf(document.activeElement as HTMLElement);
      const step = e.shiftKey ? -1 : 1;
      nodes[(at + step + nodes.length) % nodes.length].focus();
      e.preventDefault();
      return;
    }
    // Arrows, Home/End and Page keys work on a day. The page is right to left, so the arrow
    // pointing right goes to the earlier day.
    if (!(e.target instanceof HTMLElement) || !e.target.dataset.day) return;
    const rtl = getComputedStyle(ref.current as Element).direction === "rtl";
    const sideways = rtl ? -1 : 1;
    const weekday = jalaliWeekday(cursor.jy, cursor.jm, cursor.jd); // 0 = Saturday
    let next: JalaliDate | null = null;
    switch (e.key) {
      case "ArrowRight": next = addDays(cursor, sideways); break;
      case "ArrowLeft": next = addDays(cursor, -sideways); break;
      case "ArrowUp": next = addDays(cursor, -7); break;
      case "ArrowDown": next = addDays(cursor, 7); break;
      case "Home": next = addDays(cursor, -weekday); break;
      case "End": next = addDays(cursor, 6 - weekday); break;
      case "PageUp": next = addMonths(cursor, e.shiftKey ? -12 : -1); break;
      case "PageDown": next = addMonths(cursor, e.shiftKey ? 12 : 1); break;
    }
    if (next) {
      e.preventDefault();
      moveCursor(next);
    }
  };

  const view = { jy: cursor.jy, jm: cursor.jm };
  const daysInMonth = jalaliMonthLength(view.jy, view.jm);
  const firstWeekday = jalaliWeekday(view.jy, view.jm, 1); // 0 = Sat .. 6 = Fri
  const cells: (number | null)[] = [
    ...Array.from({ length: firstWeekday }, () => null),
    ...Array.from({ length: daysInMonth }, (_, i) => i + 1),
  ];

  return createPortal(
    <div
      ref={ref}
      role="dialog"
      aria-label={t("Date")}
      tabIndex={-1}
      onKeyDown={onKeyDown}
      className="jcal glass-strong blur-sm anim-pop-in"
      style={{ left: pos.x, top: pos.y, visibility: pos.ready ? "visible" : "hidden" }}
    >
      <div className="jcal__head">
        {/* Chevrons are mirrored in right-to-left layouts (shell.css): "left" here points right. */}
        <button type="button" className="jcal__nav" aria-label={t("Previous month")} onClick={() => setCursor(addMonths(cursor, -1))}>
          <Icon name="chevron-left" size={14} />
        </button>
        <div className="jcal__title">
          <span className="jcal__month">{JALALI_MONTHS[view.jm - 1]}</span>
          <div className="jcal__year">
            <button type="button" className="jcal__ynav" aria-label={t("Previous year")} onClick={() => setCursor(addMonths(cursor, -12))}>
              −
            </button>
            <span className="tnum">{view.jy}</span>
            <button type="button" className="jcal__ynav" aria-label={t("Next year")} onClick={() => setCursor(addMonths(cursor, 12))}>
              +
            </button>
          </div>
        </div>
        <button type="button" className="jcal__nav" aria-label={t("Next month")} onClick={() => setCursor(addMonths(cursor, 1))}>
          <Icon name="chevron-right" size={14} />
        </button>
      </div>

      <div className="jcal__wds" aria-hidden="true">
        {JALALI_WEEKDAYS_SHORT.map((w, i) => (
          <span key={i} title={JALALI_WEEKDAYS[i]}>
            {w}
          </span>
        ))}
      </div>

      <div className="jcal__grid" role="group" aria-label={`${JALALI_MONTHS[view.jm - 1]} ${view.jy}`}>
        {cells.map((day, idx) => {
          if (day === null) return <span key={`e-${idx}`} className="jcal__empty" />;
          const isSelected = selected?.jy === view.jy && selected?.jm === view.jm && selected?.jd === day;
          const isToday = today.jy === view.jy && today.jm === view.jm && today.jd === day;
          return (
            <button
              key={day}
              type="button"
              data-day={day}
              tabIndex={day === cursor.jd ? 0 : -1}
              className={`jcal__day tnum${isSelected ? " is-selected" : ""}${isToday ? " is-today" : ""}`}
              aria-label={formatJalaliNamed({ ...view, jd: day })}
              aria-pressed={isSelected}
              aria-current={isToday ? "date" : undefined}
              onClick={() => onSelect(view.jy, view.jm, day)}
            >
              {day}
            </button>
          );
        })}
      </div>

      <div className="jcal__foot">
        <button type="button" className="jcal__today" onClick={() => onSelect(today.jy, today.jm, today.jd)}>
          {t("Today")}
        </button>
      </div>
    </div>,
    document.body,
  );
}
