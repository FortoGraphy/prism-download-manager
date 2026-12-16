// Settings › Statistics: how much Prism downloaded, on which days, from which sites and of what
// kind. Totals the core keeps on this computer (stats.rs): a download counts once it finishes,
// and removing it from the list later keeps it counted.

import { type ReactNode, useEffect, useState } from "react";
import { Icon, type IconName } from "../../design/icons";
import { api, onCoreEvent } from "../../lib/api";
import { formatBytes } from "../../lib/format";
import { getLocale, t } from "../../lib/i18n";
import { categoryIcon, displayName } from "../../lib/present";
import { useApp } from "../../lib/store";
import type { Statistics, StatTotal } from "../../lib/types";
import { attempt } from "../../lib/ui";

const pad = (n: number) => String(n).padStart(2, "0");

/** A day as the core writes it (`2026-12-02`), on this computer's clock. */
export const dayKey = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

/** The last `n` days, oldest first and today last. */
export function lastDays(n: number, now = new Date()): string[] {
  return Array.from({ length: n }, (_, i) => dayKey(new Date(now.getFullYear(), now.getMonth(), now.getDate() - (n - 1 - i))));
}

/** Files and bytes of those days. */
export function sumDays(days: StatTotal[], keys: string[]): { files: number; bytes: number } {
  const want = new Set(keys);
  return days.reduce((sum, d) => (want.has(d.key) ? { files: sum.files + d.files, bytes: sum.bytes + d.bytes } : sum), { files: 0, bytes: 0 });
}

/** Gridlines for amounts up to `max` bytes: 0 and round steps of one unit (KB, MB, GB…). */
export function byteTicks(max: number): number[] {
  if (!(max > 0)) return [0];
  const unit = 1024 ** Math.max(0, Math.floor(Math.log(max) / Math.log(1024)));
  const v = max / unit;
  const step = [1, 2, 5, 10, 20, 50, 100, 200, 500].find((s) => v / s <= 4) ?? 1000;
  const top = Math.ceil(v / step);
  return Array.from({ length: top + 1 }, (_, i) => i * step * unit);
}

/** A day of the chart in short words ("2 Dec"). Noon, so no clock change moves it a day. */
const dayLabel = (key: string) => new Intl.DateTimeFormat(getLocale(), { day: "numeric", month: "short" }).format(new Date(`${key}T12:00:00`));

const filesText = (files: number) => t("{count} files", { count: files });

/** Keep only host names, even when a user pastes a URL. Reject a bad edit as a whole. */
export function statisticsSites(entries: string[]): string[] | null {
  const sites = new Set<string>();
  for (const entry of entries) {
    const input = entry.trim().replace(/^\*\./, "");
    try {
      const url = new URL(input.includes("://") ? input : `https://${input}`);
      const host = url.hostname.toLowerCase().replace(/^www\./, "").replace(/\.$/, "");
      if (!host || host.includes("*") || host.startsWith(".") || host.includes("..")) return null;
      sites.add(host);
    } catch {
      return null;
    }
  }
  return [...sites];
}

export function StatisticsSection({ filtered }: { filtered: boolean }) {
  const [stats, setStats] = useState<Statistics | null>(null);
  const [asking, setAsking] = useState(false);
  const categories = useApp((s) => s.categories);

  useEffect(() => {
    let alive = true;
    const load = () => void api.statistics().then((s) => alive && setStats(s), () => undefined);
    load();
    // A download that finishes while the page is open counts at once.
    let off: (() => void) | undefined;
    void onCoreEvent((e) => e.type === "completed" && load()).then((u) => (alive ? (off = u) : u()));
    return () => {
      alive = false;
      off?.();
    };
  }, []);

  const days = stats?.days ?? [];
  const tiles: [string, { files: number; bytes: number }][] = [
    [t("Today"), sumDays(days, lastDays(1))],
    [t("Last 7 days"), sumDays(days, lastDays(7))],
    [t("Last 30 days"), sumDays(days, lastDays(30))],
    [t("All time"), stats?.total ?? { files: 0, bytes: 0 }],
  ];
  const since = days[0]?.key;
  const empty = !!stats && stats.total.files === 0;

  const clear = () => {
    setAsking(false);
    void attempt(
      api.clearStatistics().then(() => api.statistics().then(setStats)),
      t("Could not clear the statistics"),
    );
  };

  return (
    <>
      <p className="lead">{t("How much Prism downloaded, when, and from where. Counted on this computer only.")}</p>
      <div className="stiles">
        {tiles.map(([label, v]) => (
          <div key={label} className="stile card">
            <div className="stile__l">{label}</div>
            <div className="stile__v">{stats ? formatBytes(v.bytes) : "—"}</div>
            <div className="stile__s">{stats ? filesText(v.files) : ""}</div>
          </div>
        ))}
      </div>
      <Group title={t("Last 30 days")}>
        {empty ? (
          <p className="snone">
            <Icon name="stats" size={18} />
            {filtered ? t("No downloads to show.") : t("Nothing finished yet. Downloads count here once they finish.")}
          </p>
        ) : (
          <DaysChart days={days} />
        )}
      </Group>
      {!empty && stats && (
        <div className="twocol">
          <Group title={t("Top sites")}>
            <Ranking rows={stats.hosts.map((h) => ({ key: h.key || "-", label: h.key || t("Other"), icon: h.key === "BitTorrent" ? "magnet" : "globe", files: h.files, bytes: h.bytes }))} />
          </Group>
          <Group title={t("By category")}>
            <Ranking
              rows={stats.categories.map((c) => {
                const cat = categories.find((x) => x.id === c.key);
                return { key: c.key, label: cat ? displayName(cat.name) : t("Other"), icon: cat ? categoryIcon(cat) : "other", files: c.files, bytes: c.bytes };
              })}
            />
          </Group>
        </div>
      )}
      <Group>
        <div className="srow">
          <div className="srow__txt">
            <div className="srow__t1">{asking ? t("Clear the statistics?") : t("Counted on this computer")}</div>
            <div className="srow__t2">
              {asking
                ? filtered
                  ? t("This also clears statistics for hidden sites. This can't be undone.")
                  : t("They start again from zero. This can't be undone.")
                : since
                  ? t("Since {date}. Downloads removed from the list stay counted.", { date: new Date(`${since}T12:00:00`).toLocaleDateString(getLocale(), { day: "numeric", month: "long", year: "numeric" }) })
                  : t("Downloads removed from the list stay counted.")}
            </div>
          </div>
          {asking ? (
            <div className="inline">
              <button type="button" className="btn btn--ghost" onClick={() => setAsking(false)}>
                {t("Cancel")}
              </button>
              <button type="button" className="btn btn--danger-solid" onClick={clear}>
                {t("Clear")}
              </button>
            </div>
          ) : (
            <button type="button" className="btn" disabled={!stats || (empty && !filtered)} onClick={() => setAsking(true)}>
              {t("Clear statistics…")}
            </button>
          )}
        </div>
      </Group>
    </>
  );
}

function Group({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <div className="group">
      {title && <div className="group__t">{title}</div>}
      <div className="card">{children}</div>
    </div>
  );
}

/** Bytes per day over the last 30 days: one column a day, today last. */
function DaysChart({ days }: { days: StatTotal[] }) {
  const keys = lastDays(30);
  const by = new Map(days.map((d) => [d.key, d]));
  const values = keys.map((key) => by.get(key) ?? { key, files: 0, bytes: 0 });
  const ticks = byteTicks(Math.max(0, ...values.map((v) => v.bytes)));
  const top = ticks[ticks.length - 1] || 1;
  const sum = sumDays(days, keys);
  return (
    <div className="schart" role="img" aria-label={`${t("Last 30 days")}: ${formatBytes(sum.bytes)}, ${filesText(sum.files)}`}>
      <div className="schart__plot">
        {ticks.map((v) => (
          <div key={v} className="schart__grid" style={{ bottom: `${(v / top) * 100}%` }}>
            <span>{v ? formatBytes(v, 0) : "0"}</span>
          </div>
        ))}
        <div className="schart__cols">
          {values.map((d) => (
            <div key={d.key} className="schart__col" data-tip={`${dayLabel(d.key)} · ${formatBytes(d.bytes)} · ${filesText(d.files)}`} data-tip-now="">
              {d.bytes > 0 && <i style={{ height: `max(3px, ${(d.bytes / top) * 100}%)` }} />}
            </div>
          ))}
        </div>
      </div>
      <div className="schart__x">
        <span>{dayLabel(keys[0])}</span>
        <span>{dayLabel(keys[15])}</span>
        <span>{t("Today")}</span>
      </div>
    </div>
  );
}

/** Sites or categories, most first, each with a bar as long as its share of the first. */
function Ranking({ rows }: { rows: { key: string; label: string; icon: IconName; files: number; bytes: number }[] }) {
  const max = Math.max(1, ...rows.map((r) => r.bytes));
  return (
    <div className="srank">
      {rows.map((r) => (
        <div key={r.key} className="srank__row">
          <div className="srank__top">
            <Icon name={r.icon} size={14} />
            <span className="srank__name">{r.label}</span>
            <span className="srank__v">
              {formatBytes(r.bytes)}
              <small> · {filesText(r.files)}</small>
            </span>
          </div>
          <div className="srank__bar">
            <i style={{ width: `${Math.max(1, (r.bytes / max) * 100)}%` }} />
          </div>
        </div>
      ))}
    </div>
  );
}
