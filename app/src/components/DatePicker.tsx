import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../design/icons";
import { isJalaliCalendar, t } from "../lib/i18n";
import {
  dateToJalali,
  formatJalaliNumeric,
  gregorianToJalali,
  JALALI_MONTHS,
  JALALI_WEEKDAYS,
  JALALI_WEEKDAYS_SHORT,
  jalaliMonthLength,
  jalaliToGregorian,
  jalaliWeekday,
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
            setOpen(false);
          }}
          onClose={() => setOpen(false)}
        />
      )}
    </>
  );
}

function JalaliCalendarPopover({
  anchor,
  selected,
  today,
  onSelect,
  onClose,
}: {
  anchor: HTMLElement;
  selected: { jy: number; jm: number; jd: number } | null;
  today: { jy: number; jm: number; jd: number };
  onSelect: (jy: number, jm: number, jd: number) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [view, setView] = useState(() => ({
    jy: selected?.jy ?? today.jy,
    jm: selected?.jm ?? today.jm,
  }));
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

  useEffect(() => {
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (ref.current?.contains(target) || anchor.contains(target)) return;
      onClose();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [anchor, onClose]);

  const stepMonth = (delta: number) => {
    setView(({ jy, jm }) => {
      let nextM = jm + delta;
      let nextY = jy;
      while (nextM < 1) {
        nextM += 12;
        nextY -= 1;
      }
      while (nextM > 12) {
        nextM -= 12;
        nextY += 1;
      }
      return { jy: Math.max(1200, Math.min(1600, nextY)), jm: nextM };
    });
  };

  const stepYear = (delta: number) => {
    setView(({ jy, jm }) => ({ jy: Math.max(1200, Math.min(1600, jy + delta)), jm }));
  };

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
      className="glass glass--elevated jcal"
      style={{ left: pos.x, top: pos.y, visibility: pos.ready ? "visible" : "hidden" }}
    >
      <div className="jcal__head">
        <button type="button" className="jcal__nav" aria-label={t("Previous month")} onClick={() => stepMonth(-1)}>
          <Icon name="chevron-right" size={14} />
        </button>
        <div className="jcal__title">
          <span className="jcal__month">{JALALI_MONTHS[view.jm - 1]}</span>
          <div className="jcal__year">
            <button type="button" className="jcal__ynav" aria-label={t("Previous year")} onClick={() => stepYear(-1)}>
              −
            </button>
            <span className="tnum">{view.jy}</span>
            <button type="button" className="jcal__ynav" aria-label={t("Next year")} onClick={() => stepYear(1)}>
              +
            </button>
          </div>
        </div>
        <button type="button" className="jcal__nav" aria-label={t("Next month")} onClick={() => stepMonth(1)}>
          <Icon name="chevron-left" size={14} />
        </button>
      </div>

      <div className="jcal__wds" aria-hidden="true">
        {JALALI_WEEKDAYS_SHORT.map((w, i) => (
          <span key={i} title={JALALI_WEEKDAYS[i]}>
            {w}
          </span>
        ))}
      </div>

      <div className="jcal__grid" role="grid">
        {cells.map((day, idx) => {
          if (day === null) return <span key={`e-${idx}`} className="jcal__empty" />;
          const isSelected = selected?.jy === view.jy && selected?.jm === view.jm && selected?.jd === day;
          const isToday = today.jy === view.jy && today.jm === view.jm && today.jd === day;
          return (
            <button
              key={day}
              type="button"
              className={`jcal__day tnum${isSelected ? " is-selected" : ""}${isToday ? " is-today" : ""}`}
              aria-pressed={isSelected}
              onClick={() => onSelect(view.jy, view.jm, day)}
            >
              {day}
            </button>
          );
        })}
      </div>

      <div className="jcal__foot">
        <button
          type="button"
          className="jcal__today"
          onClick={() => onSelect(today.jy, today.jm, today.jd)}
        >
          {t("Today")}
        </button>
      </div>
    </div>,
    document.body,
  );
}
