// Solar Hijri (Jalali / Persian) calendar conversion and formatting.
//
// The conversion follows jalaali-js (https://github.com/jalaali/jalaali-js), MIT License,
// Copyright (c) 2015 Behrang Noruzi Niya, which implements Kazimierz Borkowski's leap-year
// breaks table (matching the official Iranian calendar: 1399, 1403 and 1408 are leap years,
// 1404 is a common one). See THIRD_PARTY.md.

/** Gregorian years the converter accepts: jalaali-js throws outside Jalali -61…3177. */
export const MIN_GREGORIAN_YEAR = 622;
export const MAX_GREGORIAN_YEAR = 3798;
/** Jalali years the date picker offers (well inside what converts both ways). */
export const MIN_JALALI_YEAR = 1;
export const MAX_JALALI_YEAR = 3000;

export interface JalaliDate {
  jy: number;
  jm: number;
  jd: number;
}

export interface GregorianDate {
  gy: number;
  gm: number;
  gd: number;
}

export const JALALI_MONTHS = [
  "فروردین",
  "اردیبهشت",
  "خرداد",
  "تیر",
  "مرداد",
  "شهریور",
  "مهر",
  "آبان",
  "آذر",
  "دی",
  "بهمن",
  "اسفند",
] as const;

/** Persian week starts on Saturday (شنبه). */
export const JALALI_WEEKDAYS_SHORT = ["ش", "ی", "د", "س", "چ", "پ", "ج"] as const;

export const JALALI_WEEKDAYS = [
  "شنبه",
  "یکشنبه",
  "دوشنبه",
  "سه‌شنبه",
  "چهارشنبه",
  "پنجشنبه",
  "جمعه",
] as const;

const BREAKS = [-61, 9, 38, 199, 426, 686, 756, 818, 1111, 1181, 1210, 1635, 2060, 2097, 2192, 2262, 2324, 2394, 2456, 3178];

const div = (a: number, b: number) => ~~(a / b);
const mod = (a: number, b: number) => a - ~~(a / b) * b;
const pad2 = (n: number) => String(n).padStart(2, "0");

function jalCal(jy: number): { leap: number; gy: number; march: number } {
  const bl = BREAKS.length;
  const gy = jy + 621;
  let leapJ = -14;
  let jp = BREAKS[0];
  let jump = 0;

  if (jy < jp || jy >= BREAKS[bl - 1]) {
    throw new RangeError(`Invalid Jalali year ${jy}`);
  }

  for (let i = 1; i < bl; i++) {
    const jm = BREAKS[i];
    jump = jm - jp;
    if (jy < jm) break;
    leapJ = leapJ + div(jump, 33) * 8 + div(mod(jump, 33), 4);
    jp = jm;
  }
  let n = jy - jp;
  leapJ = leapJ + div(n, 33) * 8 + div(mod(n, 33) + 3, 4);
  if (mod(jump, 33) === 4 && jump - n === 4) {
    leapJ += 1;
  }

  const leapG = div(gy, 4) - div((div(gy, 100) + 1) * 3, 4) - 150;
  const march = 20 + leapJ - leapG;

  if (jump - n < 6) {
    n = n - jump + div(jump + 4, 33) * 33;
  }
  let leap = mod(mod(n + 1, 33) - 1, 4);
  if (leap === -1) {
    leap = 4;
  }

  return { leap, gy, march };
}

function g2d(gy: number, gm: number, gd: number): number {
  let d = div((gy + div(gm - 8, 6) + 100100) * 1461, 4) + div(153 * mod(gm + 9, 12) + 2, 5) + gd - 34840408;
  d = d - div(div(gy + 100100 + div(gm - 8, 6), 100) * 3, 4) + 752;
  return d;
}

function d2g(jdn: number): GregorianDate {
  let j = 4 * jdn + 139361631;
  j = j + div(div(4 * jdn + 183187720, 146097) * 3, 4) * 4 - 3908;
  const i = div(mod(j, 1461), 4) * 5 + 308;
  const gd = div(mod(i, 153), 5) + 1;
  const gm = mod(div(i, 153), 12) + 1;
  const gy = div(j, 1461) - 100100 + div(8 - gm, 6);
  return { gy, gm, gd };
}

function j2d(jy: number, jm: number, jd: number): number {
  const r = jalCal(jy);
  return g2d(r.gy, 3, r.march) + (jm - 1) * 31 - div(jm, 7) * (jm - 7) + jd - 1;
}

function d2j(jdn: number): JalaliDate {
  const gy = d2g(jdn).gy;
  let jy = gy - 621;
  const r = jalCal(jy);
  const jdn1f = g2d(gy, 3, r.march);
  let k = jdn - jdn1f;
  if (k >= 0) {
    if (k <= 185) {
      const jm = 1 + div(k, 31);
      const jd = mod(k, 31) + 1;
      return { jy, jm, jd };
    }
    k -= 186;
  } else {
    jy -= 1;
    k += 179;
    if (r.leap === 1) k += 1;
  }
  const jm = 7 + div(k, 30);
  const jd = mod(k, 30) + 1;
  return { jy, jm, jd };
}

/** Whether `jy` is a Jalali leap year (Esfand has 30 days instead of 29). */
export function isJalaliLeapYear(jy: number): boolean {
  return jalCal(jy).leap === 0;
}

/** Number of days in Jalali month `jm` (1–12) of year `jy`. */
export function jalaliMonthLength(jy: number, jm: number): number {
  if (jm <= 6) return 31;
  if (jm <= 11) return 30;
  return isJalaliLeapYear(jy) ? 30 : 29;
}

/** Converts a Gregorian date (1-based month and day) to Jalali. */
export function gregorianToJalali(gy: number, gm: number, gd: number): JalaliDate {
  return d2j(g2d(gy, gm, gd));
}

/** Converts a Jalali date (1-based month and day) to Gregorian. */
export function jalaliToGregorian(jy: number, jm: number, jd: number): GregorianDate {
  return d2g(j2d(jy, jm, jd));
}

/** Converts a local JS Date to a Jalali date. */
export function dateToJalali(d: Date): JalaliDate {
  return gregorianToJalali(d.getFullYear(), d.getMonth() + 1, d.getDate());
}

/** Weekday index of a Jalali date, where 0 = Saturday (شنبه) and 6 = Friday (جمعه). */
export function jalaliWeekday(jy: number, jm: number, jd: number): number {
  const { gy, gm, gd } = jalaliToGregorian(jy, jm, jd);
  const jsDay = new Date(gy, gm - 1, gd).getDay(); // 0 = Sunday .. 6 = Saturday
  return (jsDay + 1) % 7;
}

/** Parses an ISO Gregorian date string (`YYYY-MM-DD`). */
export function parseIsoDate(iso: string): GregorianDate | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso.trim());
  if (!m) return null;
  const gy = Number(m[1]);
  const gm = Number(m[2]);
  const gd = Number(m[3]);
  if (gy < MIN_GREGORIAN_YEAR || gy > MAX_GREGORIAN_YEAR) return null;
  if (gm < 1 || gm > 12 || gd < 1 || gd > 31) return null;
  const check = new Date(gy, gm - 1, gd);
  if (check.getFullYear() !== gy || check.getMonth() !== gm - 1 || check.getDate() !== gd) return null;
  return { gy, gm, gd };
}

/** Formats a Gregorian date as ISO `YYYY-MM-DD`. */
export function toIsoDate(gy: number, gm: number, gd: number): string {
  return `${String(gy).padStart(4, "0")}-${pad2(gm)}-${pad2(gd)}`;
}

/** Formats a Jalali date as numeric `YYYY/MM/DD` (Western digits, matching the rest of Prism's UI). */
export function formatJalaliNumeric(j: JalaliDate): string {
  return `${String(j.jy).padStart(4, "0")}/${pad2(j.jm)}/${pad2(j.jd)}`;
}

/** Formats a Jalali date with Persian month name, e.g. `15 مهر` or `15 مهر 1405`. */
export function formatJalaliNamed(j: JalaliDate, includeYear = true): string {
  const month = JALALI_MONTHS[j.jm - 1] ?? "";
  return includeYear ? `${j.jd} ${month} ${j.jy}` : `${j.jd} ${month}`;
}

/** Formats an ISO Gregorian date (`YYYY-MM-DD`) as numeric Jalali (`YYYY/MM/DD`), or returns it as-is if invalid. */
export function isoToJalaliNumeric(iso: string): string {
  const g = parseIsoDate(iso);
  if (!g) return iso;
  return formatJalaliNumeric(gregorianToJalali(g.gy, g.gm, g.gd));
}

/** Formats an ISO Gregorian date (`YYYY-MM-DD`) with Persian month name, or returns it as-is if invalid. */
export function isoToJalaliNamed(iso: string, includeYear = true): string {
  const g = parseIsoDate(iso);
  if (!g) return iso;
  return formatJalaliNamed(gregorianToJalali(g.gy, g.gm, g.gd), includeYear);
}
