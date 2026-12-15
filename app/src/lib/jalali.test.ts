import { afterEach, describe, expect, it } from "vitest";
import { formatDate, formatDateKey, formatDayLabel, formatFullDate, formatScheduleDateTime } from "./format";
import { isJalaliCalendar, setCalendar, setLanguage } from "./i18n";
import {
  formatJalaliNamed,
  formatJalaliNumeric,
  gregorianToJalali,
  isJalaliLeapYear,
  isoToJalaliNumeric,
  jalaliMonthLength,
  jalaliToGregorian,
  jalaliWeekday,
  parseIsoDate,
  toIsoDate,
} from "./jalali";

describe("Jalali calendar math", () => {
  it("identifies Iranian astronomical leap years accurately (including 1403 leap / 1404 common / 1408 leap)", () => {
    const leapYears = [1391, 1395, 1399, 1403, 1408, 1412, 1416];
    const commonYears = [1398, 1400, 1401, 1402, 1404, 1405, 1406, 1407, 1409];
    for (const y of leapYears) {
      expect(isJalaliLeapYear(y), `${y} should be leap`).toBe(true);
      expect(jalaliMonthLength(y, 12), `Esfand ${y}`).toBe(30);
    }
    for (const y of commonYears) {
      expect(isJalaliLeapYear(y), `${y} should be common`).toBe(false);
      expect(jalaliMonthLength(y, 12), `Esfand ${y}`).toBe(29);
    }
    expect([1, 2, 3, 4, 5, 6].map((m) => jalaliMonthLength(1405, m))).toEqual([31, 31, 31, 31, 31, 31]);
    expect([7, 8, 9, 10, 11].map((m) => jalaliMonthLength(1405, m))).toEqual([30, 30, 30, 30, 30]);
  });

  it("converts known Gregorian and Jalali boundary dates accurately", () => {
    const cases: [[number, number, number], [number, number, number]][] = [
      [[2021, 3, 20], [1399, 12, 30]], // Leap day 30 Esfand 1399
      [[2021, 3, 21], [1400, 1, 1]],
      [[2024, 3, 20], [1403, 1, 1]],   // Nowruz 1403 (Gregorian leap year)
      [[2025, 3, 20], [1403, 12, 30]], // Leap day 30 Esfand 1403
      [[2025, 3, 21], [1404, 1, 1]],   // Nowruz 1404
      [[2026, 3, 20], [1404, 12, 29]], // Last day of common year 1404
      [[2026, 3, 21], [1405, 1, 1]],   // Nowruz 1405
      [[2026, 12, 12], [1405, 9, 21]],
      [[2030, 3, 20], [1408, 12, 30]], // Leap day 30 Esfand 1408 (5-year gap)
      [[2030, 3, 21], [1409, 1, 1]],
    ];
    for (const [[gy, gm, gd], [jy, jm, jd]] of cases) {
      expect(gregorianToJalali(gy, gm, gd)).toEqual({ jy, jm, jd });
      expect(jalaliToGregorian(jy, jm, jd)).toEqual({ gy, gm, gd });
    }
  });

  it("round-trips every day from 1950 to 2050 cleanly", () => {
    const start = Date.UTC(1950, 0, 1);
    const end = Date.UTC(2050, 11, 31);
    let prevJ: { jy: number; jm: number; jd: number } | null = null;
    for (let t = start; t <= end; t += 86_400_000) {
      const d = new Date(t);
      const gy = d.getUTCFullYear();
      const gm = d.getUTCMonth() + 1;
      const gd = d.getUTCDate();
      const j = gregorianToJalali(gy, gm, gd);
      expect(jalaliToGregorian(j.jy, j.jm, j.jd)).toEqual({ gy, gm, gd });
      if (prevJ) {
        if (prevJ.jd < jalaliMonthLength(prevJ.jy, prevJ.jm)) {
          expect(j).toEqual({ jy: prevJ.jy, jm: prevJ.jm, jd: prevJ.jd + 1 });
        } else if (prevJ.jm < 12) {
          expect(j).toEqual({ jy: prevJ.jy, jm: prevJ.jm + 1, jd: 1 });
        } else {
          expect(j).toEqual({ jy: prevJ.jy + 1, jm: 1, jd: 1 });
        }
      }
      prevJ = j;
    }
  });

  it("computes Saturday-first weekdays and formats dates", () => {
    // 2026-12-12 is Saturday -> 0 (شنبه), 2026-12-18 is Friday -> 6 (جمعه)
    expect(jalaliWeekday(1405, 9, 21)).toBe(0);
    expect(jalaliWeekday(1405, 9, 27)).toBe(6);
    expect(formatJalaliNumeric({ jy: 1405, jm: 9, jd: 21 })).toBe("1405/09/21");
    expect(formatJalaliNamed({ jy: 1405, jm: 9, jd: 21 }, true)).toBe("21 آذر 1405");
    expect(formatJalaliNamed({ jy: 1405, jm: 9, jd: 21 }, false)).toBe("21 آذر");
    expect(parseIsoDate("2026-12-12")).toEqual({ gy: 2026, gm: 12, gd: 12 });
    expect(parseIsoDate("2026-02-30")).toBeNull();
    // Years the converter can't handle are not dates (a native input accepts up to 275760).
    expect(parseIsoDate("9999-12-31")).toBeNull();
    expect(parseIsoDate("0500-01-01")).toBeNull();
    expect(parseIsoDate("3798-12-31")).not.toBeNull();
    expect(() => gregorianToJalali(3798, 12, 31)).not.toThrow();
    expect(() => gregorianToJalali(622, 1, 1)).not.toThrow();
    expect(isoToJalaliNumeric("9999-12-31")).toBe("9999-12-31");
    expect(toIsoDate(2026, 3, 5)).toBe("2026-03-05");
  });
});

describe("calendar setting and date formatters", () => {
  afterEach(() => {
    setLanguage("en");
    setCalendar("jalali");
  });

  it("only enables Jalali when language is Persian and calendar is jalali", () => {
    setLanguage("en");
    setCalendar("jalali");
    expect(isJalaliCalendar()).toBe(false);

    setLanguage("fa");
    expect(isJalaliCalendar()).toBe(true);

    setCalendar("gregorian");
    expect(isJalaliCalendar()).toBe(false);
  });

  it("formats dates, schedule runs, and statistics labels according to the calendar setting", () => {
    setLanguage("fa");
    setCalendar("jalali");
    expect(formatDateKey("2026-10-15")).toBe("1405/07/23");
    expect(formatScheduleDateTime("2026-10-15 02:00")).toBe("1405/07/23 02:00");
    expect(formatDayLabel("2026-10-15")).toBe("23 مهر");
    expect(formatFullDate("2026-10-15")).toBe("23 مهر 1405");
    expect(formatDate(new Date(2024, 2, 20, 12, 0).getTime())).toBe("1 فروردین 1403");

    setCalendar("gregorian");
    expect(formatDateKey("2026-10-15")).toBe("2026-10-15");
    expect(formatScheduleDateTime("2026-10-15 02:00")).toBe("2026-10-15 02:00");
    expect(formatFullDate("2026-10-15")).not.toContain("مهر");
  });
});
