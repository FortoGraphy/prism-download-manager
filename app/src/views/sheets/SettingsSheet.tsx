import { checkForUpdates } from "../UpdateBanner";
import { SIDEBAR_SECTIONS } from "../Sidebar";
import { TOOLBAR_TOOLS } from "../Toolbar";
import { BrowserConnect, useExtensionStatus } from "../BrowserConnect";
import { type ReactNode, type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ListField, NumberField, RateField, Row, Segmented, Select, Slider, Switch, TextField } from "../../components/Controls";
import { ColorPicker } from "../../components/ColorPicker";
import { BrandTile, LogoMark } from "../../components/LogoMark";
import { Icon, type IconName } from "../../design/icons";
import { type DeepPartial, patchSettings } from "../../lib/actions";
import { api, type HfContext, type IntegrationStatus, type ToolStatus } from "../../lib/api";
import { inkOn, parseHex, setCustomAccent } from "../../lib/color";
import { formatAgo, formatDate, formatScheduleDateTime } from "../../lib/format";
import { getLanguage, getLocale, LANGUAGES, t, tk } from "../../lib/i18n";
import { needsRepair } from "../../lib/integration";
import { neverOpens, normalizeType } from "../../lib/openTypes";
import { DISCORD_URL, openUrl, REPO_URL } from "../../lib/links";
import { categoryIcon, displayName } from "../../lib/present";
import { activeProfileOf, applyProfilePatch, createProfile, deleteProfilePatch, duplicateProfile, updateProfilePatch } from "../../lib/proxyProfiles";
import { COMPLETE_SOUNDS, SOUND_FILE_EXTENSIONS } from "../../lib/sounds";
import { playSound, useApp } from "../../lib/store";
import type { Calendar, Settings } from "../../lib/types";
import { attempt, toast, useUi } from "../../lib/ui";
import { copyText, pickFile, pickFolder, pickSavePath } from "../../lib/win";
import { scheduleSummary } from "./SchedulerSheet";
import { StatisticsSection } from "./StatisticsSection";
import { IS_LINUX, IS_MAC, IS_WINDOWS, keyLabel } from "../../lib/platform";
import { demoHost } from "../../lib/demoHost";
import { versionNewer } from "../../lib/version";
import { UI_SCALES } from "../../lib/zoom";

type Section = { id: string; label: string; icon: IconName; group?: boolean };
export const SECTIONS: Section[] = (
  [
    { id: "general", label: tk("General"), icon: "settings" },
    { id: "appearance", label: tk("Appearance"), icon: "sun" },
    { id: "downloads", label: tk("Downloads"), icon: "download" },
    { id: "connection", label: tk("Connection"), icon: "globe" },
    { id: "proxy", label: tk("Proxy"), icon: "proxy" },
    { id: "speed", label: tk("Speed & queues"), icon: "speed-limiter" },
    { id: "capture", label: tk("File types & capture"), icon: "filter", group: true },
    { id: "categories", label: tk("Categories"), icon: "all" },
    { id: "browser", label: tk("Browser integration"), icon: "browser" },
    { id: "video", label: tk("Video & streams"), icon: "video" },
    { id: "models", label: tk("AI models"), icon: "model" },
    { id: "scheduler", label: tk("Scheduler"), icon: "scheduler" },
    { id: "sounds", label: tk("Notifications & sounds"), icon: "bell", group: true },
    { id: "security", label: tk("Security & antivirus"), icon: "shield" },
    { id: "automation", label: tk("MCP & CLI"), icon: "terminal" },
    { id: "advanced", label: tk("Advanced"), icon: "options" },
    { id: "shortcuts", label: tk("Keyboard shortcuts"), icon: "list" },
    { id: "statistics", label: tk("Statistics"), icon: "stats" },
    { id: "about", label: tk("About Prism"), icon: "info" },
  ] as Section[]
).filter((x) => !(x.id === "browser" && demoHost())); // the website's live demo has no browser to connect

const save = (patch: DeepPartial<Settings>) => void patchSettings(patch);
const DEFAULT_HUB = "https://huggingface.co";
const MIRROR = "https://hf-mirror.com";

/** The texts search looks at: group names, and each setting's title and hint. */
const TEXTS = ".group__t, .srow__t1, .srow__t2";

/** Lower case without accents, so "Zvuky" finds "zvuky", "stazeni" finds "stažení" and "duong dan" finds "Đường dẫn". */
const fold = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replace(/đ/g, "d");

/** Each section's texts in the current language, from a static render of its body: the index
 *  follows whatever the sections show, and no effects run (nothing is asked from the core). */
async function buildIndex(s: Settings): Promise<Map<string, string[]>> {
  const { renderToStaticMarkup } = await import("react-dom/server");
  const parser = new DOMParser();
  const index = new Map<string, string[]>();
  for (const { id } of SECTIONS) {
    try {
      const doc = parser.parseFromString(renderToStaticMarkup(<SectionBody id={id} s={s} />), "text/html");
      index.set(id, [...doc.querySelectorAll(TEXTS)].map((n) => fold(n.textContent ?? "")));
    } catch {
      // Found by its name only.
    }
  }
  return index;
}

/** The search index, built once a search starts (again when the settings change). */
function useSearchIndex(on: boolean, s: Settings | null) {
  const [index, setIndex] = useState<{ s: Settings; texts: Map<string, string[]> } | null>(null);
  useEffect(() => {
    if (!on || !s || index?.s === s) return;
    let alive = true;
    void buildIndex(s).then(
      (texts) => alive && setIndex({ s, texts }),
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [on, s, index]);
  return index?.texts;
}

/** Marks the open section's settings that match and scrolls to the first one. */
function useSearchHits(body: RefObject<HTMLDivElement | null>, query: string, cur: string, s: Settings | null) {
  const scrolled = useRef("");
  useEffect(() => {
    const el = body.current;
    if (!el) return;
    let first: Element | undefined;
    for (const n of el.querySelectorAll(".group__t, .srow")) {
      const texts = n.matches(".srow") ? [...n.querySelectorAll(".srow__t1, .srow__t2")] : [n];
      const hit = !!query && texts.some((x) => fold(x.textContent ?? "").includes(query));
      n.toggleAttribute("data-hit", hit);
      if (hit) first ??= n;
    }
    // Into view once per section and query (not again when a setting changes).
    const key = `${cur}\n${query}`;
    if (first && scrolled.current !== key) {
      const box = el.parentElement?.getBoundingClientRect();
      const row = first.getBoundingClientRect();
      if (!box || row.top < box.top || row.bottom > box.bottom) first.scrollIntoView({ block: "center" });
    }
    scrolled.current = key;
  }, [body, query, cur, s]);
}

export function SettingsSheet({ section }: { section?: string }) {
  const [cur, setCur] = useState(section ?? "general");
  const [q, setQ] = useState("");
  const s = useApp((st) => st.settings);
  const query = fold(q.trim());
  const index = useSearchIndex(!!query, s);
  const body = useRef<HTMLDivElement>(null);
  useSearchHits(body, query, cur, s);
  if (!s) return null;
  const list = query ? SECTIONS.filter((x) => fold(t(x.label)).includes(query) || index?.get(x.id)?.some((text) => text.includes(query))) : SECTIONS;
  const meta = SECTIONS.find((x) => x.id === cur) ?? SECTIONS[0];
  return (
    <div className="settings">
      <aside className="snav">
        <label className="input">
          <Icon name="search" size={15} />
          <input
            placeholder={t("Search settings")}
            aria-label={t("Search settings")}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && query && list.length) setCur(list[0].id);
              // Esc clears the search first; the next one closes Settings.
              if (e.key === "Escape" && q) {
                e.stopPropagation();
                setQ("");
              }
            }}
          />
          {q && (
            <button type="button" className="search__clear" aria-label={t("Clear search")} onClick={() => setQ("")}>
              <Icon name="close" size={13} />
            </button>
          )}
        </label>
        <nav aria-label={t("Settings sections")}>
          {!list.length && !fold(t("Join Discord")).includes(query) && <p className="snav__none">{t("No matches for “{search}”", { search: q.trim() })}</p>}
          {list.map((x) => (
            <div key={x.id}>
              {x.group && !query && <div className="grp" />}
              <button type="button" className="side-item" aria-current={x.id === cur ? "true" : undefined} onClick={() => setCur(x.id)}>
                <Icon name={x.icon} size={16} />
                <span className="side-item__label">{t(x.label)}</span>
              </button>
            </div>
          ))}
        </nav>
        {(!query || fold(t("Join Discord")).includes(query)) && (
          <button type="button" className="side-item snav__discord" data-tip={t("Opens the invitation to the Prism server")} onClick={() => void attempt(openUrl(DISCORD_URL))}>
            <DiscordLogo />
            <span className="side-item__label">{t("Join Discord")}</span>
            <Icon name="external" size={13} className="snav__out" />
          </button>
        )}
      </aside>
      <section className="scontent" aria-label={t(meta.label)}>
        <div className="sbody" key={cur} ref={body}>
          <h1>{t(meta.label)}</h1>
          <SectionBody id={cur} s={s} />
        </div>
      </section>
    </div>
  );
}

/** Discord's own mark (its brand colour comes from CSS). */
function DiscordLogo() {
  return (
    <svg className="snav__logo" width={16} height={16} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M20.317 4.3698a19.7913 19.7913 0 00-4.8851-1.5152.0741.0741 0 00-.0785.0371c-.211.3753-.4447.8648-.6083 1.2495-1.8447-.2762-3.68-.2762-5.4868 0-.1636-.3933-.4058-.8742-.6177-1.2495a.077.077 0 00-.0785-.037 19.7363 19.7363 0 00-4.8852 1.515.0699.0699 0 00-.0321.0277C.5334 9.0458-.319 13.5799.0992 18.0578a.0824.0824 0 00.0312.0561c2.0528 1.5076 4.0413 2.4228 5.9929 3.0294a.0777.0777 0 00.0842-.0276c.4616-.6304.8731-1.2952 1.226-1.9942a.076.076 0 00-.0416-.1057c-.6528-.2476-1.2743-.5495-1.8722-.8923a.077.077 0 01-.0076-.1277c.1258-.0943.2517-.1923.3718-.2914a.0743.0743 0 01.0776-.0105c3.9278 1.7933 8.18 1.7933 12.0614 0a.0739.0739 0 01.0785.0095c.1202.099.246.1981.3728.2924a.077.077 0 01-.0066.1276 12.2986 12.2986 0 01-1.873.8914.0766.0766 0 00-.0407.1067c.3604.698.7719 1.3628 1.225 1.9932a.076.076 0 00.0842.0286c1.961-.6067 3.9495-1.5219 6.0023-3.0294a.077.077 0 00.0313-.0552c.5004-5.177-.8382-9.6739-3.5485-13.6604a.061.061 0 00-.0312-.0286zM8.02 15.3312c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9555-2.4189 2.157-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.9555 2.4189-2.1569 2.4189zm7.9748 0c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9554-2.4189 2.1569-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.946 2.4189-2.1568 2.4189Z" />
    </svg>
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

/**
 * A sound to play: Prism's (the built-in ones, or just "Prism's sound"), the user's own file
 * (shown by its name), or "Choose a file…" (#67). Picking one plays it; `onPick` gets the new
 * value and, for a newly chosen file, its path.
 */
function SoundSelect({ label, kind, file, value, builtIn, onPick }: { label: string; kind: string; file: string; value: string; builtIn?: { value: string; label: string }[]; onPick: (v: string, file?: string) => void }) {
  const fileName = file.split(/[\\/]/).pop();
  const options = [
    ...(builtIn ?? [{ value: "default", label: t("Prism's sound") }]),
    ...(file ? [{ value: "custom", label: fileName ?? file }] : []),
    { value: "choose", label: t("Choose a file…") },
  ];
  // The setting arrives a moment after saving; play what was picked meanwhile.
  const preview = (v: string) => setTimeout(() => playSound(kind, kind === "complete" ? v : undefined), 150);
  return (
    <Select
      label={label}
      value={value}
      onChange={(v) => {
        if (v !== "choose") {
          onPick(v);
          preview(v);
          return;
        }
        void pickFile([{ name: t("Audio files"), extensions: SOUND_FILE_EXTENSIONS }]).then((p) => {
          if (!p) return;
          onPick("custom", p);
          preview("custom");
        });
      }}
      options={options}
    />
  );
}

/**
 * A short list edited as chips: type and press Enter (or a comma) to add, × to remove.
 * `clean` turns what was typed into the kept value; `refuse` says why a value can't be added.
 * `secret` shows the values as dots until the eye is pressed (archive passwords).
 */
function ChipList({ values, onChange, label, placeholder, clean = (v) => v.trim(), refuse, secret }: { values: string[]; onChange: (v: string[]) => void; label: string; placeholder?: string; clean?: (v: string) => string; refuse?: (v: string) => string | null; secret?: boolean }) {
  const [draft, setDraft] = useState("");
  const [note, setNote] = useState<string | null>(null);
  const [shown, setShown] = useState(false);
  const add = () => {
    const parts = secret ? [draft] : draft.split(/[,;\s]+/);
    const next = [...values];
    let why: string | null = null;
    for (const part of parts.map(clean).filter(Boolean)) {
      const no = refuse?.(part) ?? null;
      if (no) why = no;
      else if (!next.includes(part)) next.push(part);
    }
    setNote(why);
    setDraft("");
    if (next.length !== values.length) onChange(next);
  };
  return (
    <div className="chiplist">
      <div className="chips">
        {values.map((v, i) => (
          <span key={`${i}-${v}`} className="chip chip--edit">
            <span className={secret && !shown ? "chip__secret" : "t-mono"}>{secret && !shown ? "••••••" : v}</span>
            <button type="button" className="chip__x" aria-label={t("Remove {name}", { name: secret ? t("password {number}", { number: i + 1 }) : v })} onClick={() => onChange(values.filter((_, j) => j !== i))}>
              <Icon name="close" size={11} strokeWidth={2.2} />
            </button>
          </span>
        ))}
        <input
          className="chiplist__input"
          type={secret ? "password" : "text"}
          value={draft}
          aria-label={label}
          placeholder={placeholder}
          spellCheck={false}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" || (!secret && e.key === ",")) {
              e.preventDefault();
              add();
            } else if (e.key === "Backspace" && !draft && values.length) onChange(values.slice(0, -1));
          }}
          onBlur={() => draft.trim() && add()}
        />
        {secret && values.length > 0 && (
          <button type="button" className="btn btn--icon btn--sm" aria-label={shown ? t("Hide passwords") : t("Show passwords")} data-tip={shown ? t("Hide passwords") : t("Show passwords")} onClick={() => setShown(!shown)}>
            <Icon name="eye" size={14} />
          </button>
        )}
      </div>
      {note && <div className="chiplist__note">{note}</div>}
    </div>
  );
}

const Toggle = ({ title, hint, value, onChange, disabled }: { title: string; hint?: string; value: boolean; onChange: (v: boolean) => void; disabled?: boolean }) => (
  <Row title={title} hint={hint}>
    <Switch checked={value} label={title} onChange={onChange} disabled={disabled} />
  </Row>
);

function SectionBody({ id, s }: { id: string; s: Settings }) {
  switch (id) {
    case "general": {
      // macOS calls the notification area the menu bar, and the texts say so everywhere else.
      const mac = document.documentElement.dataset.os === "mac";
      const noTray = s.general.hideTrayIcon;
      return (
        <>
          <p className="lead">{t("How Prism starts and behaves in the background.")}</p>
          <div className="guide-card">
            <span className="guide-card__icon" aria-hidden>
              <Icon name="star" size={18} />
            </span>
            <div className="guide-card__txt">
              <b>{t("Setup guide")}</b>
              <span>{t("Go through the main settings step by step: language, look, layout and downloads. Nothing changes until you save.")}</span>
            </div>
            <button type="button" className="btn btn--primary" onClick={() => useUi.getState().openSheet({ kind: "guide" })}>
              {t("Start the guide")}
            </button>
          </div>
          <Group title={t("Language")}>
            <Row title={t("Language")} hint={t("Prism follows your system's language unless you pick one here")}>
              <Select
                label={t("Language")}
                value={s.general.language}
                onChange={(v) => save({ general: { language: v } })}
                options={[{ value: "", label: t("Same as the system") }, ...LANGUAGES.map((l) => ({ value: l.code as string, label: l.name }))]}
                width={200}
              />
            </Row>
            {getLanguage() === "fa" && (
              <Row title={t("Calendar")} hint={t("Calendar used for dates and date pickers")}>
                <Segmented<Calendar>
                  label={t("Calendar")}
                  value={s.general.calendar ?? "jalali"}
                  onChange={(v) => save({ general: { calendar: v } })}
                  options={[
                    { value: "jalali", label: t("Solar Hijri") },
                    { value: "gregorian", label: t("Gregorian") },
                  ]}
                />
              </Row>
            )}
          </Group>
          <Group title={t("Startup")}>
            <Toggle
              title={t("Launch at startup")}
              hint={mac ? t("Opens at login and waits in the menu bar") : t("Start with Windows, minimized to the tray")}
              value={s.general.launchAtStartup}
              onChange={async (v) => {
                await attempt(api.setAutostart(v), t("Could not change autostart"));
                save({ general: { launchAtStartup: v } });
              }}
            />
            <Toggle title={t("Start minimized")} value={s.general.startMinimized} onChange={(v) => save({ general: { startMinimized: v } })} />
            <Toggle
              title={t("Continue downloads when Prism starts")}
              hint={t("What was downloading or waiting in a queue when Prism closed starts again")}
              value={s.downloads.continueOnStart ?? false}
              onChange={(v) => save({ downloads: { continueOnStart: v } })}
            />
            <Row title={t("Open on")}>
              <Segmented
                size="sm"
                label={t("Open on")}
                value={s.appearance.startView === "unfinished" ? "unfinished" : "all"}
                onChange={(v) => save({ appearance: { startView: v } })}
                options={[
                  { value: "all", label: t("All downloads") },
                  { value: "unfinished", label: t("Unfinished") },
                ]}
              />
            </Row>
            <Toggle
              title={mac ? t("Close button keeps Prism in the menu bar") : t("Close button hides to the tray")}
              hint={noTray ? t("Downloads keep running; quit with the power button in the toolbar") : mac ? t("Downloads keep running; quit from the menu bar icon") : t("Downloads keep running; quit from the tray menu")}
              value={s.general.closeToTray}
              onChange={(v) => save({ general: { closeToTray: v } })}
            />
            <Toggle
              title={mac ? t("Hide the menu bar icon") : t("Hide the tray icon")}
              hint={mac ? t("No menu bar icon; start Prism again to open its window.") : t("No tray icon; start Prism again to open its window.")}
              value={s.general.hideTrayIcon}
              onChange={(v) => save({ general: { hideTrayIcon: v } })}
            />
            {mac && (
              <Toggle title={t("Hide the Dock icon")} hint={t("While Prism waits in the menu bar. The icon is back while its window is open")} value={s.general.hideDockIcon} onChange={(v) => save({ general: { hideDockIcon: v } })} />
            )}
          </Group>
          <Group title={t("Updates")}>
            <Toggle title={t("Check for updates automatically")} hint={t("Prism asks before installing; it restarts by itself and your downloads continue")} value={s.general.checkUpdates} onChange={(v) => save({ general: { checkUpdates: v } })} />
            <Toggle
              title={t("Show announcements")}
              hint={t("Now and then, news from Prism's authors, like a new community or a survey. Prism downloads one small file from GitHub for them and sends nothing about you.")}
              value={s.announcements?.enabled ?? true}
              onChange={async (v) => {
                await patchSettings({ announcements: { enabled: v } });
                if (v) void api.announcementsCheck().catch(() => undefined);
              }}
            />
          </Group>
          <Group title={t("Windows")}>
            <Toggle title={t("Show the Download File dialog")} hint={t("Off = new downloads start immediately with default settings")} value={s.general.showCaptureDialog} onChange={(v) => save({ general: { showCaptureDialog: v } })} />
            {s.general.showCaptureDialog && (
              <Toggle title={t("Skip it for files with a category")} hint={t("Videos, music, documents… start right away in their category's folder; other files still ask")} value={s.general.skipDialogForCategorized} onChange={(v) => save({ general: { skipDialogForCategorized: v } })} />
            )}
            <SecondaryDownloadSetting preference={s.downloads.secondaryAction} />
            <Toggle title={t("Open a progress window for new downloads")} value={s.general.showProgressWindow} onChange={(v) => save({ general: { showProgressWindow: v } })} />
            {s.general.showProgressWindow && (
              <Toggle title={t("Only while the main window is closed")} hint={t("With the list on screen, downloads show there")} value={s.general.progressWindowInBackgroundOnly} onChange={(v) => save({ general: { progressWindowInBackgroundOnly: v } })} />
            )}
            <Toggle title={t("Show the completion dialog")} value={s.general.showCompletionDialog} onChange={(v) => save({ general: { showCompletionDialog: v } })} />
            {s.general.showCompletionDialog && (
              <Toggle title={t("Only while the main window is closed")} hint={t("With the list on screen, downloads show there")} value={s.general.completionWindowInBackgroundOnly} onChange={(v) => save({ general: { completionWindowInBackgroundOnly: v } })} />
            )}
            {s.general.showCompletionDialog && (
              <Toggle title={t("Not for downloads in a queue")} hint={t("They finish with a notification instead")} value={s.general.noCompletionWindowForQueues ?? false} onChange={(v) => save({ general: { noCompletionWindowForQueues: v } })} />
            )}
          </Group>
          <Group title={t("Deleting")}>
            <Toggle title={t("Confirm before deleting")} value={s.general.confirmDelete} onChange={(v) => save({ general: { confirmDelete: v } })} />
            <Toggle title={t("Use the trash")} hint={t("Deleted downloads can be restored until you empty the trash")} value={s.general.useTrash} onChange={(v) => save({ general: { useTrash: v } })} />
            <Toggle
              title={t("Remove downloads whose files were deleted")}
              hint={t("Finished downloads leave the list once their file is gone from the computer")}
              value={s.general.removeDeletedFiles}
              onChange={async (v) => {
                // Saved first: the core checks the setting before it removes anything.
                await patchSettings({ general: { removeDeletedFiles: v } });
                if (v) void api.removeDeletedFiles().catch(() => {});
              }}
            />
            <Row title={t("Remove finished downloads from the list")} hint={t("Their files stay, and so do downloads kept with Keep in list")}>
              <Select
                label={t("Remove finished downloads from the list")}
                value={s.general.removeFinishedAtOnce ? "now" : String(s.general.removeFinishedAfterDays ?? 0)}
                onChange={async (v) => {
                  await patchSettings({ general: { removeFinishedAtOnce: v === "now", removeFinishedAfterDays: v === "now" ? 0 : Number(v) } });
                  void api.removeOldFinished().catch(() => {});
                }}
                options={[
                  { value: "0", label: t("Never") },
                  { value: "now", label: t("Right away") },
                  { value: "1", label: t("After a day") },
                  { value: "7", label: t("After a week") },
                  { value: "30", label: t("After a month") },
                ]}
                width={170}
              />
            </Row>
          </Group>
          <Group title={t("Clipboard")}>
            <Toggle title={t("Watch the clipboard for links")} value={s.clipboard.monitor} onChange={(v) => save({ clipboard: { monitor: v } })} />
            <Toggle title={t("Ask before adding copied links")} hint={t("Off = copied links go straight into the list, to start whenever you want")} value={s.clipboard.ask} onChange={(v) => save({ clipboard: { ask: v } })} />
          </Group>
        </>
      );
    }
    case "appearance":
      return <Appearance s={s} />;
    case "downloads":
      return (
        <>
          <Group title={t("Where files go")}>
            <Row title={t("Default folder")} hint={s.downloads.defaultDir}>
              <button type="button" className="btn" onClick={() => void pickFolder(s.downloads.defaultDir).then((p) => p && save({ downloads: { defaultDir: p } }))}>
                <Icon name="folder-open" size={15} /> {t("Change…")}
              </button>
            </Row>
            <Toggle title={t("Sort into category folders")} hint={t("Video → Downloads\\Video, Programs → Downloads\\Programs …")} value={s.downloads.useCategoryFolders} onChange={(v) => save({ downloads: { useCategoryFolders: v } })} />
            <Row title={t("When the file already exists")}>
              <Select
                label={t("When the file already exists")}
                value={s.downloads.conflict}
                onChange={(v) => save({ downloads: { conflict: v } })}
                options={[
                  { value: "ask", label: t("Ask me") },
                  { value: "rename", label: t("Rename the new file") },
                  { value: "overwrite", label: t("Overwrite") },
                ]}
                width={200}
              />
            </Row>
          </Group>
          <Group title={t("Engine")}>
            <Row title={t("Connections per download")} hint={t("Prism splits files into this many segments (work-stealing keeps all busy)")}>
              <NumberField value={s.downloads.defaultConnections} min={1} max={s.downloads.maxConnections} label={t("Connections per download")} onCommit={(v) => save({ downloads: { defaultConnections: v } })} width={90} />
            </Row>
            <Row title={t("Maximum connections")}>
              <NumberField value={s.downloads.maxConnections} min={1} max={64} label={t("Maximum connections")} onCommit={(v) => save({ downloads: { maxConnections: v } })} width={90} />
            </Row>
            <Row title={t("Retries before failing")} hint={t("Exponential back-off up to 30 s between attempts")}>
              <NumberField value={s.downloads.maxRetries} min={0} max={999} label={t("Retries")} onCommit={(v) => save({ downloads: { maxRetries: v } })} width={90} />
            </Row>
            <Row title={t("Downloads at once")} hint={t("0 = no limit. The others wait and start as downloads finish, queues included")}>
              <NumberField value={s.downloads.maxSimultaneous} min={0} max={50} label={t("Downloads at once")} onCommit={(v) => save({ downloads: { maxSimultaneous: v } })} width={90} />
            </Row>
            <Toggle title={t("Start downloads automatically")} value={s.downloads.autoStart} onChange={(v) => save({ downloads: { autoStart: v } })} />
            <Toggle title={t("Verify checksums when known")} value={s.downloads.verifyChecksums} onChange={(v) => save({ downloads: { verifyChecksums: v } })} />
            <Toggle title={t("Use server timestamp")} hint={t("Set downloaded file dates from the server when available")} value={s.downloads.useServerTimestamp} onChange={(v) => save({ downloads: { useServerTimestamp: v } })} />
          </Group>
          <Group title={t("When a download finishes")}>
            <Toggle title={t("Open finished files")} hint={t("Opens files of these types with their app. The download windows can change it for one download.")} value={s.downloads.openWhenFinished ?? false} onChange={(v) => save({ downloads: { openWhenFinished: v } })} />
            <Row title={t("File types to open")} hint={t("Programs and scripts never open by themselves.")} align="start">
              <ChipList
                values={s.downloads.openTypes ?? []}
                onChange={(v) => save({ downloads: { openTypes: v } })}
                label={t("File types to open")}
                placeholder={t("Add a type, e.g. pdf")}
                clean={normalizeType}
                refuse={(v) => (neverOpens(v) ? t("Prism never opens .{type} files by themselves: they could run a program.", { type: v }) : null)}
              />
            </Row>
          </Group>
          <Group title={t("Archives")}>
            <Toggle title={t("Extract archives when they finish")} hint={t("ZIP, 7z, RAR and tar files go into a new folder named after the archive, next to it.")} value={s.archives?.autoExtract ?? false} onChange={(v) => save({ archives: { autoExtract: v } })} />
            <Toggle title={t("Delete the archive after extracting")} hint={t("Only when every file came out. The archive is deleted permanently.")} value={s.archives?.deleteAfter ?? false} onChange={(v) => save({ archives: { deleteAfter: v } })} />
            <Row title={t("Archive passwords")} hint={t("Tried in this order for encrypted archives.")} align="start">
              <ChipList values={s.archives?.passwords ?? []} onChange={(v) => save({ archives: { passwords: v } })} label={t("Archive passwords")} placeholder={t("Add a password")} clean={(v) => v} secret />
            </Row>
          </Group>
        </>
      );
    case "connection":
      return (
        <>
        <Group>
          <Row title={t("HTTP version")} hint={t("HTTP/1.1 opens one TCP connection per segment — fastest for bulk transfers")}>
            <Select
              label={t("HTTP version")}
              value={s.connection.httpVersion}
              onChange={(v) => save({ connection: { httpVersion: v } })}
              options={[
                { value: "http1", label: "HTTP/1.1" },
                { value: "auto", label: t("Automatic (HTTP/2)") },
                { value: "http3", label: t("HTTP/3 (experimental)") },
              ]}
              width={210}
            />
          </Row>
          <Row title={t("Connect timeout")}>
            <NumberField value={s.connection.connectTimeoutSecs} min={1} max={300} suffix="s" label={t("Connect timeout")} onCommit={(v) => save({ connection: { connectTimeoutSecs: v } })} width={90} />
          </Row>
          <Row title={t("Read timeout")}>
            <NumberField value={s.connection.readTimeoutSecs} min={1} max={600} suffix="s" label={t("Read timeout")} onCommit={(v) => save({ connection: { readTimeoutSecs: v } })} width={90} />
          </Row>
          <Row title={t("Connections per server")} hint={t("0 = no limit; Prism also learns limits servers enforce")}>
            <NumberField value={s.connection.maxConnectionsPerHost} min={0} max={64} label={t("Connections per server")} onCommit={(v) => save({ connection: { maxConnectionsPerHost: v } })} width={90} />
          </Row>
          <Row title={t("User agent")} hint={t("Empty = a current Chrome user agent")}>
            <TextField value={s.connection.userAgent} onCommit={(v) => save({ connection: { userAgent: v } })} label={t("User agent")} mono placeholder={t("Default")} />
          </Row>
        </Group>
        <Group title={t("Torrents")}>
          <FolderRow title={t("Folder for torrents")} hint={t("Not set = by category, like other downloads")} value={s.connection.torrentFolder ?? ""} onPick={(v) => save({ connection: { torrentFolder: v } })} />
          <Toggle title={t("A folder for each torrent")} hint={t("Off = the files go straight into the save folder, unless something there has the same name")} value={!s.connection.torrentNoFolder} onChange={(v) => save({ connection: { torrentNoFolder: !v } })} />
          <FolderRow title={t("Watched folder")} hint={t("New .torrent files in it are added and start by themselves")} value={s.connection.torrentWatch ?? ""} onPick={(v) => save({ connection: { torrentWatch: v } })} />
          <Row title={t("Port for other peers")} hint={t("0 = automatic. Set the port your router or VPN forwards; Prism uses it after a restart")}>
            <NumberField value={s.connection.torrentPort ?? 0} min={0} max={65535} label={t("Port for other peers")} onCommit={(v) => save({ connection: { torrentPort: v } })} width={90} />
          </Row>
          <Row title={t("Extra trackers")} hint={t("Added to every torrent next to its own; private torrents keep only theirs")} align="start">
            <ListField value={s.connection.torrentTrackers ?? []} onCommit={(v) => save({ connection: { torrentTrackers: v } })} label={t("Extra trackers")} placeholder="udp://tracker.example.org:1337/announce" rows={3} />
          </Row>
        </Group>
        </>
      );
    case "proxy":
      return <ProxySettings s={s} />;
    case "speed":
      return <SpeedQueues s={s} />;
    case "capture":
      return (
        <>
          <Group title={t("Browser capture")}>
            <Toggle title={t("Take over downloads from the browser")} value={s.capture.enabled} onChange={(v) => save({ capture: { enabled: v } })} />
            <Row title={t("Skip with key")} hint={t("Hold this key while clicking to let the browser download instead")}>
              <Segmented
                size="sm"
                label={t("Bypass key")}
                value={s.capture.bypassKey}
                onChange={(v) => save({ capture: { bypassKey: v } })}
                options={[
                  { value: "alt", label: "Alt" },
                  { value: "ctrl", label: "Ctrl" },
                  { value: "shift", label: "Shift" },
                  { value: "none", label: t("None") },
                ]}
              />
            </Row>
            <Toggle title={t("Capture only with the key")} hint={t("Downloads stay in the browser unless you hold the key while clicking. Needs a key other than None.")} value={s.capture.holdToCapture} onChange={(v) => save({ capture: { holdToCapture: v } })} />
            <Row title={t("Ignore files smaller than")}>
              <NumberField value={s.capture.minSizeKb} min={0} max={10_000_000} suffix="KB" label={t("Minimum size")} onCommit={(v) => save({ capture: { minSizeKb: v } })} width={120} />
            </Row>
          </Group>
          <Group title={t("What to capture")}>
            <Row title={t("File extensions")} align="start">
              <ListField value={s.capture.extensions} onCommit={(v) => save({ capture: { extensions: v } })} label={t("Captured extensions")} rows={3} />
            </Row>
            <Row title={t("MIME types")} align="start">
              <ListField value={s.capture.mimeTypes} onCommit={(v) => save({ capture: { mimeTypes: v } })} label={t("Captured MIME types")} rows={2} />
            </Row>
            <Row title={t("Never capture from")} hint={t("Wildcards allowed")} align="start">
              <ListField value={s.capture.excludedSites} onCommit={(v) => save({ capture: { excludedSites: v } })} label={t("Excluded sites")} rows={2} placeholder="*.example.com" />
            </Row>
            <Row title={t("Browser sign-in")} hint={t("The cookies and sign-in headers the browser sends with a download, for files that need you signed in")}>
              <Select
                label={t("Browser sign-in")}
                value={s.capture.browserSession ?? "all"}
                onChange={(v) => save({ capture: { browserSession: v as "all" | "sites" | "off" } })}
                options={[
                  { value: "all", label: t("From every site") },
                  { value: "sites", label: t("Only from the sites below") },
                  { value: "off", label: t("From no site") },
                ]}
              />
            </Row>
            {s.capture.browserSession === "sites" && (
              <Row title={t("Sites that may sign in")} hint={t("The page or the file's address; wildcards allowed")} align="start">
                <ListField value={s.capture.sessionSites ?? []} onCommit={(v) => save({ capture: { sessionSites: v } })} label={t("Sites that may sign in")} rows={2} placeholder="*.example.com" />
              </Row>
            )}
          </Group>
          <Group title={t("Video button")}>
            <Toggle title={t("Show “Download video” on web pages")} value={s.capture.videoButton} onChange={(v) => save({ capture: { videoButton: v } })} />
            <Row title={t("Only for videos longer than")}>
              <NumberField value={s.capture.videoMinDurationSecs} min={0} max={36000} suffix="s" label={t("Minimum video duration")} onCommit={(v) => save({ capture: { videoMinDurationSecs: v } })} width={100} />
            </Row>
          </Group>
        </>
      );
    case "categories":
      return <Categories />;
    case "browser":
      return <BrowserIntegration />;
    case "video":
      return <Video s={s} />;
    case "models":
      return <Models s={s} />;
    case "scheduler":
      return <SchedulerShortcut />;
    case "sounds":
      return (
        <>
          <Group title={t("Notifications")}>
            <Toggle title={t("System notifications")} hint={t("When downloads finish or fail while Prism is in the background")} value={s.general.notifications} onChange={(v) => save({ general: { notifications: v } })} />
          </Group>
          <Group title={t("Sounds")}>
            <Toggle title={t("Play sounds")} value={s.sounds.enabled} onChange={(v) => save({ sounds: { enabled: v } })} />
            <Toggle title={t("Download complete")} value={s.sounds.onComplete} onChange={(v) => save({ sounds: { onComplete: v } })} />
            <Row title={t("Download complete sound")} hint={t("Plays when you pick one. A file of your own plays up to 5 seconds")}>
              <SoundSelect
                label={t("Download complete sound")}
                kind="complete"
                file={s.sounds.customComplete}
                value={s.sounds.completeSound === "custom" && s.sounds.customComplete ? "custom" : COMPLETE_SOUNDS.some((c) => c.id === s.sounds.completeSound) ? s.sounds.completeSound : "classic"}
                builtIn={COMPLETE_SOUNDS.map((c) => ({ value: c.id, label: t(c.name) }))}
                onPick={(v, file) => save({ sounds: { completeSound: v, ...(file !== undefined ? { customComplete: file } : {}) } })}
              />
            </Row>
            <Toggle title={t("Download failed")} value={s.sounds.onFailed} onChange={(v) => save({ sounds: { onFailed: v } })} />
            <Row title={t("Download failed sound")}>
              <SoundSelect label={t("Download failed sound")} kind="failed" file={s.sounds.customFailed} value={s.sounds.customFailed ? "custom" : "default"} onPick={(v, file) => save({ sounds: { customFailed: v === "custom" ? (file ?? s.sounds.customFailed) : "" } })} />
            </Row>
            <Toggle title={t("Queue finished")} value={s.sounds.onQueueDone} onChange={(v) => save({ sounds: { onQueueDone: v } })} />
            <Row title={t("Queue finished sound")}>
              <SoundSelect label={t("Queue finished sound")} kind="queue" file={s.sounds.customQueue} value={s.sounds.customQueue ? "custom" : "default"} onPick={(v, file) => save({ sounds: { customQueue: v === "custom" ? (file ?? s.sounds.customQueue) : "" } })} />
            </Row>
            <Toggle title={t("Download added")} value={s.sounds.onAdded ?? false} onChange={(v) => save({ sounds: { onAdded: v } })} />
            {s.sounds.onAdded && (
              <Row title={t("Download added sound")}>
                <SoundSelect label={t("Download added sound")} kind="added" file={s.sounds.customAdded ?? ""} value={s.sounds.customAdded ? "custom" : "default"} onPick={(v, file) => save({ sounds: { customAdded: v === "custom" ? (file ?? s.sounds.customAdded ?? "") : "" } })} />
              </Row>
            )}
            <Row title={t("Volume")}>
              <div className="inline">
                <Slider value={s.sounds.volume} label={t("Volume")} onChange={(v) => save({ sounds: { volume: v } })} />
                <button type="button" className="btn btn--sm" onClick={() => playSound("complete")}>
                  <Icon name="sound" size={14} /> {t("Test")}
                </button>
              </div>
            </Row>
          </Group>
        </>
      );
    case "security":
      return (
        <Group title={t("Scan finished downloads")}>
          {IS_WINDOWS && (
            <Toggle title={t("Mark files as downloaded from the internet")} hint={t("Windows SmartScreen and Office then check them before they open")} value={s.downloads.markOfTheWeb} onChange={(v) => save({ downloads: { markOfTheWeb: v } })} />
          )}
          <Toggle title={t("Scan with an antivirus")} value={s.antivirus.enabled} onChange={(v) => save({ antivirus: { enabled: v } })} />
          <Row title={t("Scanner")}>
            <Select
              label={t("Scanner")}
              value={s.antivirus.kind}
              onChange={(v) => save({ antivirus: { kind: v } })}
              options={[
                { value: "auto", label: t("Automatic") },
                { value: "defender", label: "Microsoft Defender" },
                { value: "clamav", label: "ClamAV" },
                { value: "custom", label: t("Custom command") },
              ]}
              width={200}
            />
          </Row>
          {s.antivirus.kind === "custom" && (
            <>
              <Row title={t("Program")}>
                <div className="withbtn">
                  <TextField value={s.antivirus.command} onCommit={(v) => save({ antivirus: { command: v } })} label={t("Scanner program")} mono />
                  <button type="button" className="btn" onClick={() => void pickFile([{ name: t("Programs"), extensions: ["exe", "cmd", "bat", "sh"] }]).then((p) => p && save({ antivirus: { command: p } }))}>
                    {t("Browse…")}
                  </button>
                </div>
              </Row>
              <Row title={t("Arguments")} hint={t("[FILE] is replaced by the downloaded file path")}>
                <TextField value={s.antivirus.args} onCommit={(v) => save({ antivirus: { args: v } })} label={t("Scanner arguments")} mono placeholder='"[FILE]"' />
              </Row>
            </>
          )}
          <Row title={t("Only these extensions")} hint={t("Empty = scan every file")} align="start">
            <ListField value={s.antivirus.extensions} onCommit={(v) => save({ antivirus: { extensions: v } })} label={t("Scanned extensions")} rows={2} placeholder="exe, msi, zip" />
          </Row>
        </Group>
      );
    case "automation":
      return <Automation s={s} />;
    case "advanced":
      return <Advanced s={s} />;
    case "shortcuts":
      return <Shortcuts />;
    case "statistics":
      return <StatisticsSection />;
    case "about":
      return <About />;
    default:
      return null;
  }
}

function SecondaryDownloadSetting({ preference }: { preference?: Settings["downloads"]["secondaryAction"] }) {
  const queues = useApp((state) => state.queues);
  const title = t("Second button in download windows");
  const options = [
    { value: "later", label: t("Download later") },
    { value: "queuePicker", label: t("Add to queue") },
    ...queues.map((q) => ({ value: `queue:${q.id}`, label: t("Add to {queue}", { queue: displayName(q.name) }) })),
  ];
  const selected = preference?.type === "queue" ? `queue:${preference.queueId}` : preference?.type ?? "later";
  const fallback = queues.length ? "queuePicker" : "later";
  return (
    <Row title={title}>
      <Select
        label={title}
        options={options}
        value={options.some((option) => option.value === selected) ? selected : fallback}
        onChange={(value) => {
          const secondaryAction: Settings["downloads"]["secondaryAction"] = value === "later" || value === "queuePicker"
            ? { type: value }
            : { type: "queue", queueId: value.slice("queue:".length) };
          save({ downloads: { secondaryAction } });
        }}
        width={200}
      />
    </Row>
  );
}

// ---- sections with more logic -------------------------------------------------------

export const ACCENTS = [
  ["prism", "Prism", "#6461f2", "#5653ea"],
  ["cyan", tk("Cyan"), "#36c5e6", "#0b7fa0"],
  ["emerald", tk("Emerald"), "#2fc489", "#087f53"],
  ["amber", tk("Amber"), "#f2b54a", "#a86200"],
  ["rose", tk("Rose"), "#d03a64", "#cf3760"],
  ["graphite", tk("Graphite"), "#e6e8ee", "#1f2229"],
] as const;

/** "Custom", always the last swatch: it opens a small colour picker beside it. */
function CustomAccent({
  value,
  on,
  light,
  onPick,
  onChange,
  isSaved,
  onSave,
}: {
  value: string;
  on: boolean;
  light: boolean;
  onPick: () => void;
  onChange: (hex: string) => void;
  isSaved: (hex: string) => boolean;
  onSave: (hex: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  // Kept inside the settings page: centred under the swatch, moved in from an edge.
  useLayoutEffect(() => {
    const a = anchor.current;
    const p = pop.current;
    const box = a?.closest(".accents");
    if (!open || !a || !p || !box) return;
    const ar = a.getBoundingClientRect();
    const br = box.getBoundingClientRect();
    const x = Math.min(Math.max(ar.left + ar.width / 2 - p.offsetWidth / 2, br.left + 8), br.right - 8 - p.offsetWidth);
    p.style.left = `${x - ar.left}px`;
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => {
      if (!anchor.current?.contains(e.target as Node)) setOpen(false);
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("pointerdown", away, true);
    document.addEventListener("keydown", esc, true);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      document.removeEventListener("keydown", esc, true);
    };
  }, [open]);
  return (
    <span className="sw-anchor" ref={anchor}>
      <button
        type="button"
        className={`sw sw--custom${on ? " on" : ""}`}
        aria-pressed={on}
        aria-expanded={open}
        style={{ ["--c" as string]: value }}
        onClick={() => {
          onPick();
          setOpen((o) => !o);
        }}
      >
        <b>
          <i style={on ? { background: value, color: inkOn(value) } : undefined}>{on && <Icon name="check" size={14} strokeWidth={2.75} />}</i>
        </b>
        {t("Custom")}
      </button>
      {open && (
        <div className="cpick-pop" ref={pop}>
          <ColorPicker
            value={value}
            onPreview={(hex) => setCustomAccent(document.documentElement, hex, light ? "light" : "dark")}
            onChange={onChange}
            isSaved={isSaved}
            onSave={onSave}
          />
        </div>
      )}
    </span>
  );
}

/** The first browser extension that draws the small button on videos. */
const COMPACT_BUTTON_FROM = "1.2.14";

/**
 * The button the browser extension puts on videos (#215): the "Download" pill or a small round
 * Prism icon. An older extension doesn't know the small one, so it waits for the extension's
 * next update.
 */
function VideoButtonLook({ s }: { s: Settings }) {
  const { status } = useExtensionStatus(5000);
  const version = status?.extensionVersion ?? "";
  const ready = !!version && !versionNewer(COMPACT_BUTTON_FROM, version);
  const style = s.capture.videoButtonStyle === "compact" ? "compact" : "full";
  const cards = [
    ["full", t("Download button")],
    ["compact", t("Small Prism icon")],
  ] as const;
  return (
    <Group title={t("Button on videos")}>
      <div className="themes">
        {cards.map(([v, label]) => (
          <button
            key={v}
            type="button"
            className={`tcard${style === v ? " on" : ""}`}
            aria-pressed={style === v}
            disabled={!ready && v !== style}
            onClick={() => save({ capture: { videoButtonStyle: v } })}
          >
            <span className="tprev vprev" aria-hidden="true">
              {v === "full" ? (
                <span className="vprev__btn vprev__pill">
                  <LogoMark size={13} /> {t("Download")} <Icon name="chevron-down" size={11} />
                </span>
              ) : (
                <span className="vprev__btn vprev__round">
                  <LogoMark size={15} />
                </span>
              )}
            </span>
            {label}
          </button>
        ))}
      </div>
      {!ready && (
        <p className="vprev__soon">
          <Icon name="info" size={14} />
          {t("Update the browser extension to use the small icon.")}
        </p>
      )}
    </Group>
  );
}

function Appearance({ s }: { s: Settings }) {
  const light = document.documentElement.dataset.theme === "light";
  // The custom accent starts from the preset in use, so picking "Custom" changes nothing yet.
  const preset = ACCENTS.find(([id]) => id === (s.appearance.accent || "prism")) ?? ACCENTS[0];
  const custom = parseHex(s.appearance.customAccent) ?? (light ? preset[3] : preset[2]);
  const customOn = s.appearance.accent === "custom";
  const saved = s.appearance.savedColors ?? [];
  // Lightweight mode overrides glass, material and motion: their switches show it, and keep
  // their own values for when it's off again.
  const lightweight = !!s.appearance.lightweight;
  const themes = [
    ["light", t("Light"), "pv-light"],
    ["dark", t("Dark"), "pv-dark"],
    ["system", t("Match system"), "pv-sys"],
  ] as const;
  return (
    <>
      <p className="lead">{t("Changes apply instantly. Prism follows your system theme unless you pick one.")}</p>
      {/* #396: for older graphics cards and slow PCs, one switch near the top rather than four further down. */}
      <Group>
        <Toggle title={t("Lightweight mode")} hint={t("For older graphics cards and slow PCs: no glass, shadows or animations")} value={lightweight} onChange={(v) => save({ appearance: { lightweight: v } })} />
      </Group>
      <Group title={t("Theme")}>
        <div className="themes">
          {themes.map(([v, label, cls]) => (
            <button key={v} type="button" className={`tcard${s.appearance.theme === v ? " on" : ""}`} aria-pressed={s.appearance.theme === v} onClick={() => save({ appearance: { theme: v } })}>
              <span className={`tprev ${cls}`}>
                <span className="sb">
                  <i />
                  <i />
                  <i />
                </span>
                <span className="sh">
                  <i className="a" />
                  <i />
                  <i />
                  <i />
                </span>
              </span>
              {label}
            </button>
          ))}
        </div>
      </Group>
      <Group title={t("Accent colour")}>
        <div className="accents">
          {ACCENTS.map(([id, label, dark, lightC]) => {
            const on = (s.appearance.accent || "prism") === id;
            return (
              <button key={id} type="button" className={`sw${on ? " on" : ""}`} data-accent-id={id} aria-pressed={on} style={{ ["--c" as string]: light ? lightC : dark }} onClick={() => save({ appearance: { accent: id } })}>
                <b>{on && <Icon name="check" size={16} strokeWidth={2.5} />}</b>
                {t(label)}
              </button>
            );
          })}
          {saved.map((c) => {
            const on = customOn && custom === c;
            return (
              <span key={c} className="sw-saved">
                <button type="button" className={`sw${on ? " on" : ""}`} aria-pressed={on} style={{ ["--c" as string]: c }} title={c.toUpperCase()} onClick={() => save({ appearance: { accent: "custom", customAccent: c } })}>
                  <b style={{ color: inkOn(c) }}>{on && <Icon name="check" size={16} strokeWidth={2.5} />}</b>
                  <span className="sw__code">{c.slice(1).toUpperCase()}</span>
                </button>
                <button type="button" className="sw-saved__remove" title={t("Remove colour")} aria-label={t("Remove colour")} onClick={() => save({ appearance: { savedColors: saved.filter((x) => x !== c) } })}>
                  <Icon name="close" size={9} strokeWidth={3} />
                </button>
              </span>
            );
          })}
          <CustomAccent
            value={custom}
            on={customOn && !saved.includes(custom)}
            light={light}
            onPick={() => {
              if (!customOn) save({ appearance: { accent: "custom", customAccent: custom } });
            }}
            onChange={(hex) => save({ appearance: { accent: "custom", customAccent: hex } })}
            isSaved={(hex) => saved.includes(hex)}
            onSave={(hex) => save({ appearance: { savedColors: [...saved.filter((c) => c !== hex), hex].slice(-8) } })}
          />
          <p className="accents__note">{t("Accent tints selection, focus rings, progress and the window’s ambient light. Status colours never change.")}</p>
        </div>
      </Group>
      <VideoButtonLook s={s} />
      <div className="twocol">
        <Group title={t("Materials & motion")}>
          <Toggle title={t("Liquid glass")} hint={t("Frosted, translucent sidebar & toolbars")} value={!s.appearance.reduceTransparency && !lightweight} disabled={lightweight} onChange={(v) => save({ appearance: { reduceTransparency: !v } })} />
          <Toggle title={t("Window material")} hint={IS_MAC ? t("Vibrancy behind the window (restart window)") : t("Mica / vibrancy behind the window (restart window)")} value={s.appearance.windowMaterial && !lightweight} disabled={lightweight} onChange={(v) => save({ appearance: { windowMaterial: v } })} />
          {/* Linux (#236): GTK gives a window its title bar when it's created, so the main window opens again with it. */}
          <Toggle title={t("System title bar")} hint={IS_LINUX ? t("The system's own title bar and window frame instead of Prism's. The main window reopens to apply it.") : t("The system's own title bar and window frame instead of Prism's")} value={!!s.appearance.systemTitleBar} onChange={(v) => save({ appearance: { systemTitleBar: v } })} />
          <Row title={t("Motion")}>
            <Segmented
              size="sm"
              label={t("Motion")}
              disabled={lightweight}
              value={lightweight ? "reduced" : s.appearance.motion}
              onChange={(v) => save({ appearance: { motion: v } })}
              options={[
                { value: "system", label: t("System") },
                { value: "full", label: t("Full") },
                { value: "reduced", label: t("Reduced") },
              ]}
            />
          </Row>
        </Group>
        <Group title={t("Layout")}>
          <Row title={t("Interface size")} hint={t("Zooms all of Prism's windows, apart from the system's display scaling")}>
            <Select
              label={t("Interface size")}
              value={s.appearance.uiScale ?? 100}
              onChange={(v) => save({ appearance: { uiScale: v } })}
              options={UI_SCALES.map((n) => ({ value: n as number, label: new Intl.NumberFormat(getLocale(), { style: "percent" }).format(n / 100) }))}
              width={110}
            />
          </Row>
          <Row title={t("Font")} hint={t("The name of a font installed on this computer. Empty = Prism's own")}>
            <div className="field--font">
              <TextField value={s.appearance.uiFont ?? ""} onCommit={(v) => save({ appearance: { uiFont: v.trim() } })} label={t("Font")} placeholder="Inter" />
            </div>
          </Row>
          <Toggle title={t("Compact view")} hint={t("Just the download list, without the sidebar, details pane and tips")} value={s.appearance.compactView} onChange={(v) => save({ appearance: { compactView: v } })} />
          <Toggle title={t("Show categories")} hint={t("In the sidebar, the download windows and the list. To save everything into one folder, also turn off Sort into category folders in Downloads.")} value={s.appearance.showCategories} onChange={(v) => save({ appearance: { showCategories: v } })} />
          <Row title={t("Row density")} hint={t("Compact fits ~45% more rows")}>
            <Segmented
              size="sm"
              label={t("Row density")}
              value={s.appearance.density}
              onChange={(v) => save({ appearance: { density: v } })}
              options={[
                { value: "comfortable", label: t("Comfortable") },
                { value: "compact", label: t("Compact") },
              ]}
            />
          </Row>
          <Row title={t("Details pane")} hint={t("Connections, speed and info under the list")}>
            <Switch checked={useUi.getState().bottomOpen && !s.appearance.compactView} disabled={s.appearance.compactView} label={t("Details pane")} onChange={(v) => useUi.getState().setBottom({ bottomOpen: v })} />
          </Row>
        </Group>
      </div>
      <Group title={t("Toolbar buttons")}>
        {/* Each with its toolbar icon, to tell which button it is (#224). */}
        {TOOLBAR_TOOLS.map(([id, label, icon]) => {
          const hidden = s.appearance.hiddenTools ?? [];
          return (
            <Row
              key={id}
              title={
                <span className="inline">
                  <Icon name={icon} size={16} /> {t(label)}
                </span>
              }
            >
              <Switch
                checked={!hidden.includes(id)}
                label={t(label)}
                onChange={(v) => save({ appearance: { hiddenTools: v ? hidden.filter((x) => x !== id) : [...hidden, id] } })}
              />
            </Row>
          );
        })}
      </Group>
      <Group title={t("Sidebar sections")}>
        {SIDEBAR_SECTIONS.map(([id, label, icon]) => {
          const hidden = s.appearance.hiddenSidebar ?? [];
          return (
            <Row
              key={id}
              title={
                <span className="inline">
                  <Icon name={icon} size={16} /> {t(label)}
                </span>
              }
            >
              <Switch
                checked={!hidden.includes(id)}
                label={t(label)}
                onChange={(v) => save({ appearance: { hiddenSidebar: v ? hidden.filter((x) => x !== id) : [...hidden, id] } })}
              />
            </Row>
          );
        })}
      </Group>
    </>
  );
}

function SpeedQueues({ s }: { s: Settings }) {
  const queues = useApp((st) => st.queues);
  return (
    <>
      <Group title={t("Global speed limiter")}>
        <Toggle title={t("Limit total download speed")} hint={IS_MAC ? t("Quick toggle: ⌘L or the toolbar") : t("Quick toggle: Ctrl+L or the toolbar")} value={s.downloads.speedLimiterEnabled} onChange={(v) => save({ downloads: { speedLimiterEnabled: v } })} />
        <Toggle title={t("Start with the limiter off")} hint={t("Even if it was on when Prism closed")} value={s.downloads.limiterOffOnStart ?? false} onChange={(v) => save({ downloads: { limiterOffOnStart: v } })} />
        <Row title={t("Limit")}>
          <RateField value={s.downloads.speedLimit} onCommit={(v) => save({ downloads: { speedLimit: v } })} label={t("Speed limit")} width={150} />
        </Row>
        <Row title={t("Quick limits")} hint={t("In the Limit menu of the status bar")}>
          <div className="inline">
            {[0, 1, 2].map((i) => {
              const saved = s.downloads.speedPresets ?? [10 << 20, 2 << 20, 256 << 10];
              const presets = [0, 1, 2].map((j) => saved[j] ?? 0);
              return (
                <RateField
                  key={i}
                  value={presets[i] ?? 0}
                  onCommit={(v) => save({ downloads: { speedPresets: presets.map((p, j) => (j === i ? v : p)) } })}
                  label={t("Quick limits")}
                  width={110}
                />
              );
            })}
          </div>
        </Row>
      </Group>
      <Group title={t("Queues")}>
        {queues.map((q) => (
          <Row key={q.id} title={displayName(q.name)} hint={`${t("{count} at a time", { count: q.maxConcurrent })} · ${q.schedule.enabled ? scheduleSummary(q) : t("manual start")}${q.running ? ` · ${t("running")}` : ""}`}>
            <button type="button" className="btn btn--sm" onClick={() => useUi.getState().openSheet({ kind: "scheduler", queueId: q.id })}>
              {t("Edit…")}
            </button>
          </Row>
        ))}
      </Group>
    </>
  );
}

function Categories() {
  const cats = useApp((st) => st.categories);
  return (
    <>
      <p className="lead">{t("New downloads are sorted by extension. Built-in categories can be edited but not deleted.")}</p>
      <Group>
        {cats.map((c) => (
          <Row key={c.id} title={<span className="inline"><Icon name={categoryIcon(c)} size={16} /> {displayName(c.name)}</span>} hint={[c.extensions.slice(0, 10).join(" "), c.saveDir].filter(Boolean).join(" · ") || t("No extensions")}>
            <button type="button" className="btn btn--sm" onClick={() => useUi.getState().openDialog({ kind: "category", category: c })}>
              {t("Edit…")}
            </button>
          </Row>
        ))}
      </Group>
      <button type="button" className="btn" onClick={() => useUi.getState().openDialog({ kind: "category" })}>
        <Icon name="plus" size={15} /> {t("New category")}
      </button>
    </>
  );
}

export function useIntegration() {
  const [status, setStatus] = useState<IntegrationStatus | null>(null);
  const [dir, setDir] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    void api.integrationStatus().then(setStatus, () => undefined);
    void api.extensionDir().then(setDir, () => undefined);
  }, []);
  const repair = async () => {
    setBusy(true);
    const r = await attempt(api.repairIntegration(), t("Could not repair the integration"));
    setBusy(false);
    if (r) {
      setStatus(r);
      toast(t("Browser integration repaired"), { kind: "success" });
    }
  };
  return { status, dir, busy, repair };
}

export function IntegrationList({ status }: { status: IntegrationStatus | null }) {
  if (!status) return <p className="hint">{t("Checking…")}</p>;
  return (
    <div className="card">
      {status.browsers.map((b) => {
        const ok = b.registered && b.pointsToThisHost;
        // A Flatpak or Snap browser is sandboxed: it can't start Prism's helper at all (#170).
        if (b.installed && b.supported === false) {
          return (
            <div className="srow" key={b.browser}>
              <Icon name="browser" size={18} className="text-tertiary" />
              <div className="srow__txt">
                <div className="srow__t1">{b.name ?? b.browser}</div>
                <div className="srow__t2">{b.note?.startsWith("Snap") ? t("The Snap version can't reach Prism. Install the browser's .deb or .rpm package.") : t("The Flatpak version can't reach Prism. Install the browser's .deb or .rpm package.")}</div>
              </div>
              <span className="badge">{t("Not supported")}</span>
            </div>
          );
        }
        return (
          <div className="srow" key={b.browser}>
            <Icon name="browser" size={18} className={b.installed ? "" : "text-tertiary"} />
            <div className="srow__txt">
              <div className="srow__t1">{b.name ?? b.browser}</div>
              <div className="srow__t2">{!b.installed ? t("Not installed") : ok ? t("Native messaging host registered") : b.registered ? t("Registered for another Prism copy") : t("Not registered")}</div>
            </div>
            {b.installed && (
              <span className={`badge ${ok ? "badge--success" : "badge--warning"}`}>
                <Icon name={ok ? "status-completed" : "warning"} size={12} strokeWidth={2} />
                {ok ? t("Ready") : t("Needs repair")}
              </span>
            )}
          </div>
        );
      })}
    </div>
  );
}

function BrowserIntegration() {
  const { status: loaded, busy, repair } = useIntegration();
  const live = useExtensionStatus();
  // The banner, the guide and the browsers all show the status polled every 2 s (#291): the
  // banner used to keep what it read when the page opened.
  const status = live.status ?? loaded;
  // The repaired status comes back from the repair; read the live one again right away so it
  // doesn't show the old one until the next tick.
  const repairNow = async () => {
    await repair();
    live.refresh();
  };
  return (
    <>
      <p className="lead">{t("The Prism extension hands downloads and videos to this app through a native messaging host.")}</p>
      <div className={`banner ${status?.extensionConnected && !status.extensionOutdated ? "banner--ok" : "banner--warn"}`}>
        <Icon name={status?.extensionConnected && !status.extensionOutdated ? "status-completed" : "warning"} size={18} />
        <div>
          <b>
            {status?.extensionOutdated
              ? t("The browser runs an older extension ({version}, Prism is {appVersion})", { version: status.extensionVersion ?? "", appVersion: status.appVersion ?? "" })
              : status?.extensionConnected
                ? `${t("Extension connected")}${status.extensionVersion ? ` · ${status.extensionVersion}` : ""}`
                : t("Extension not seen recently")}
          </b>
          <div className="t-small">
            {status?.extensionOutdated
              ? status.extensionInstallType === "development"
                ? t("This one was added by hand and doesn't update by itself. Prism's extension is now in the Chrome Web Store: remove this one and add it from the store (steps below).")
                : t("Browsers don't reload an unpacked extension's files by themselves. Click ↻ Reload next to Prism on the extensions page, or restart the browser; if it stays old, remove it and load it again from the folder below.")
              : status?.lastSeen
                ? (
                    <span data-tip={t("{date} · The extension checks in about once a minute while the browser is open, also when nothing is downloading.", { date: formatDate(status.lastSeen) })}>
                      {t("Last contact from the extension: {when}", { when: formatAgo(status.lastSeen) })}
                    </span>
                  )
                : t("Install the extension, then open any web page.")}
          </div>
        </div>
        <span className="spacer" />
        {/* Always there: the extension sends people here to click it, whatever Prism thinks (#432). */}
        <button type="button" className={`btn${needsRepair(status) ? " btn--primary" : ""}`} disabled={busy} onClick={() => void repairNow()}>
          <Icon name="refresh-url" size={15} /> {busy ? t("Repairing…") : t("Repair")}
        </button>
      </div>
      <div className="group">
        <div className="group__t">{t("Install the extension")}</div>
        <BrowserConnect status={status} connected={live.connected} hideOwnStatus />
      </div>
      <div className="group">
        <div className="group__t">{t("Browsers")}</div>
        <IntegrationList status={status} />
      </div>
    </>
  );
}

/** Settings › AI models: the Hugging Face server, access token and folder (#29). */
function Models({ s }: { s: Settings }) {
  const hf = s.huggingFace;
  const [ctx, setCtx] = useState<HfContext | null>(null);
  const [custom, setCustom] = useState(() => !!hf.endpoint && hf.endpoint !== MIRROR);
  useEffect(() => {
    void api.hfContext().then(setCtx, () => undefined);
  }, [hf.endpoint, hf.token, hf.folder, s.downloads.defaultDir]);
  const server = custom ? "custom" : hf.endpoint === MIRROR ? "mirror" : "";
  const fromEnv = !hf.endpoint && ctx && ctx.endpoint !== DEFAULT_HUB;
  return (
    <>
      <Group title={t("Hugging Face")}>
        <Row title={t("Download a model")} hint={t("Find a model by its name, a link or a search. Prism picks the files worth downloading and they download one after another, each over many connections.")}>
          <button type="button" className="btn" onClick={() => void attempt(api.openWindow("model"))}>
            <Icon name="model" size={15} /> {t("Open…")}
          </button>
        </Row>
        <Row title={t("Server")} hint={fromEnv ? t("From HF_ENDPOINT: {address}", { address: ctx.endpoint }) : t("hf-mirror.com is a copy of Hugging Face for places where it is blocked.")}>
          <Select
            label={t("Server")}
            value={server}
            onChange={(v) => {
              setCustom(v === "custom");
              if (v !== "custom") save({ huggingFace: { endpoint: v === "mirror" ? MIRROR : "" } });
            }}
            options={[
              { value: "", label: "huggingface.co" },
              { value: "mirror", label: "hf-mirror.com" },
              { value: "custom", label: t("Other…") },
            ]}
            width={200}
          />
        </Row>
        {custom && (
          <Row title={t("Server address")}>
            <TextField value={hf.endpoint} onCommit={(v) => save({ huggingFace: { endpoint: v.trim() } })} label={t("Server address")} placeholder="https://" mono />
          </Row>
        )}
        <Row
          title={t("Access token")}
          hint={
            <>
              {ctx?.token === "login"
                ? t("Using the token the Hugging Face tools saved (hf auth login).")
                : ctx?.token === "environment"
                  ? t("Using the token from HF_TOKEN.")
                  : t("For gated and private models. Sent only to the server above, never stored with the downloads.")}{" "}
              <button type="button" className="linkbtn" onClick={() => void openUrl("https://huggingface.co/settings/tokens")}>
                {t("Create a token")}
              </button>
            </>
          }
        >
          <TextField value={hf.token} onCommit={(v) => save({ huggingFace: { token: v.trim() } })} type="password" label={t("Access token")} placeholder="hf_…" mono />
        </Row>
        <Row title={t("Models folder")} hint={ctx?.folder}>
          {hf.folder && (
            <button type="button" className="btn btn--ghost" onClick={() => save({ huggingFace: { folder: "" } })}>
              {t("Reset")}
            </button>
          )}
          <button type="button" className="btn" onClick={() => void pickFolder(ctx?.folder ?? hf.folder).then((p) => p && save({ huggingFace: { folder: p } }))}>
            <Icon name="folder-open" size={15} /> {t("Change…")}
          </button>
        </Row>
      </Group>
    </>
  );
}

function Video({ s }: { s: Settings }) {
  const [tools, setTools] = useState<ToolStatus | null>(null);
  const [busy, setBusy] = useState<"" | "ensure" | "update">("");
  useEffect(() => {
    void api.toolStatus().then(setTools, () => undefined);
  }, []);
  const run = async (kind: "ensure" | "update") => {
    setBusy(kind);
    const r = kind === "ensure" ? await attempt(api.ensureTools(), t("Could not install the tools")) : await attempt(api.updateYtdlp(), t("Could not update yt-dlp"));
    setBusy("");
    if (r) {
      toast(kind === "ensure" ? t("Video tools ready") : t("yt-dlp is up to date"), { kind: "success" });
      void api.toolStatus().then(setTools);
    }
  };
  const tool = (key: keyof ToolStatus, label: string) => {
    const info = tools?.[key];
    return (
      <Row key={key} title={label} hint={info ? `${info.version ?? t("unknown version")} · ${info.source}${info.path ? ` · ${info.path}` : ""}` : t("Checking…")}>
        <span className={`badge ${info && info.source !== "missing" ? "badge--success" : "badge--warning"}`}>{info && info.source !== "missing" ? (info.source === "managed" ? t("Managed") : info.source === "system" ? t("System") : t("Custom")) : t("Missing")}</span>
      </Row>
    );
  };
  return (
    <>
      <Group title={t("Tools")}>
        {tool("ytDlp", "yt-dlp")}
        {tool("ffmpeg", "ffmpeg")}
        {tool("deno", t("Deno (YouTube signatures)"))}
        <Row title={t("Keep yt-dlp updated automatically")}>
          <Switch checked={s.video.autoUpdate} label={t("Auto-update yt-dlp")} onChange={(v) => save({ video: { autoUpdate: v } })} />
        </Row>
        <div className="srow srow--actions">
          <button type="button" className="btn" disabled={!!busy} onClick={() => run("ensure")}>
            {busy === "ensure" ? t("Installing…") : t("Install / repair tools")}
          </button>
          <button type="button" className="btn" disabled={!!busy} onClick={() => run("update")}>
            {busy === "update" ? t("Updating…") : t("Update yt-dlp now")}
          </button>
        </div>
      </Group>
      <Group title={t("Defaults")}>
        <Row title={t("Preferred quality")}>
          <Select
            label={t("Preferred quality")}
            value={s.video.preferredHeight}
            onChange={(v) => save({ video: { preferredHeight: v } })}
            options={[2160, 1440, 1080, 720, 480].map((h) => ({ value: h, label: `${h}p` }))}
            width={140}
          />
        </Row>
        <Row title={t("Preferred codec")} hint={t("Used when a video comes in several codecs at the same quality")}>
          <Select
            label={t("Preferred codec")}
            value={s.video.preferredCodec ?? ""}
            onChange={(v) => save({ video: { preferredCodec: v } })}
            options={[
              { value: "", label: t("Automatic") },
              { value: "av1", label: "AV1" },
              { value: "vp9", label: "VP9" },
              { value: "h264", label: "H.264" },
            ]}
            width={140}
          />
        </Row>
        <Row title={t("Container")}>
          <Segmented size="sm" label={t("Container")} value={s.video.container} onChange={(v) => save({ video: { container: v } })} options={["mp4", "mkv", "webm"].map((c) => ({ value: c, label: c.toUpperCase() }))} />
        </Row>
        <Toggle title={t("Save {format} downloads as MP4", { format: "TS, MKV" })} hint={t("Copy compatible tracks without re-encoding. Requires FFmpeg and FFprobe.")} value={s.video.remuxToMp4 ?? false} onChange={(v) => save({ video: { remuxToMp4: v, ...(!v && { removeAfterRemux: false }) } })} />
        {s.video.remuxToMp4 && (
          <Toggle title={t("Permanently delete the original after verifying the MP4")} value={s.video.removeAfterRemux ?? false} onChange={(v) => save({ video: { removeAfterRemux: v } })} />
        )}
        <Row title={t("Audio format")}>
          <Segmented size="sm" label={t("Audio format")} value={s.video.audioFormat} onChange={(v) => save({ video: { audioFormat: v } })} options={["mp3", "m4a", "opus", "flac"].map((c) => ({ value: c, label: c.toUpperCase() }))} />
        </Row>
        <Toggle title={t("Embed subtitles")} value={s.video.embedSubtitles} onChange={(v) => save({ video: { embedSubtitles: v } })} />
        <Toggle title={t("Save subtitles as files")} hint={t("Next to the video, as .srt or .vtt")} value={s.video.writeSubtitles ?? false} onChange={(v) => save({ video: { writeSubtitles: v } })} />
        {s.video.writeSubtitles && (
          <Row title={t("Subtitle files")} hint={t("SRT plays in almost every player")}>
            <Segmented size="sm" label={t("Subtitle files")} value={s.video.subtitleFormat ?? "srt"} onChange={(v) => save({ video: { subtitleFormat: v } })} options={[{ value: "srt", label: "SRT" }, { value: "original", label: t("Original") }]} />
          </Row>
        )}
        <Row title={t("Subtitle languages")} hint={t("e.g. en.*, cs, all")}>
          <TextField value={s.video.subtitleLangs} onCommit={(v) => save({ video: { subtitleLangs: v } })} label={t("Subtitle languages")} mono />
        </Row>
        <Toggle title={t("Auto-generated subtitles")} hint={t("When a video has none in these languages")} value={s.video.autoSubtitles ?? false} onChange={(v) => save({ video: { autoSubtitles: v } })} />
        <Toggle title={t("Embed thumbnail")} value={s.video.embedThumbnail} onChange={(v) => save({ video: { embedThumbnail: v } })} />
        <Toggle title={t("Embed metadata")} value={s.video.embedMetadata} onChange={(v) => save({ video: { embedMetadata: v } })} />
        <Toggle title={t("Embed chapters")} value={s.video.embedChapters} onChange={(v) => save({ video: { embedChapters: v } })} />
        <Row title="SponsorBlock">
          <Segmented
            size="sm"
            label="SponsorBlock"
            value={s.video.sponsorblock}
            onChange={(v) => save({ video: { sponsorblock: v } })}
            options={[
              { value: "off", label: t("Off") },
              { value: "mark", label: t("Mark chapters") },
              { value: "remove", label: t("Remove") },
            ]}
          />
        </Row>
        <Toggle title={t("Accelerate with Prism’s engine")} hint={t("Multi-connection download of direct formats, then merge with ffmpeg")} value={s.video.accelerate} onChange={(v) => save({ video: { accelerate: v } })} />
        <Row title={t("Cookies from browser")} hint={t("Lets yt-dlp access age-restricted / member videos. On Windows, Chrome and Edge lock their cookies while open: Firefox works best")}>
          <Select
            label={t("Cookies from browser")}
            value={s.video.cookiesFromBrowser}
            onChange={(v) => save({ video: { cookiesFromBrowser: v } })}
            options={["", "chrome", "edge", "firefox", "brave", "opera", "vivaldi"].map((b) => ({ value: b, label: b ? b[0].toUpperCase() + b.slice(1) : t("None") }))}
            width={140}
          />
        </Row>
        <Row title={t("File name template")}>
          <TextField value={s.video.fileTemplate} onCommit={(v) => save({ video: { fileTemplate: v } })} label={t("File name template")} mono />
        </Row>
        <Toggle title={t("Number playlist videos")} hint={t("Starts each file name with the video's position in the playlist: 01 - Title")} value={s.video.numberPlaylistVideos} onChange={(v) => save({ video: { numberPlaylistVideos: v } })} />
        <Toggle title={t("Put playlists in their own folder")} hint={t("Named after the playlist, inside the download folder")} value={s.video.playlistFolder ?? false} onChange={(v) => save({ video: { playlistFolder: v } })} />
      </Group>
      <Group title={t("Custom tool paths")}>
        <Row title="yt-dlp" hint={t("Empty = managed by Prism")}>
          <TextField value={s.video.ytdlpPath} onCommit={(v) => save({ video: { ytdlpPath: v } })} label={t("yt-dlp path")} mono placeholder={t("Managed")} />
        </Row>
        <Row title="ffmpeg" hint={t("Empty = managed / system")}>
          <TextField value={s.video.ffmpegPath} onCommit={(v) => save({ video: { ffmpegPath: v } })} label={t("ffmpeg path")} mono placeholder={t("Managed")} />
        </Row>
      </Group>
    </>
  );
}

function SchedulerShortcut() {
  const queues = useApp((st) => st.queues);
  const [next, setNext] = useState<[string, string | null][]>([]);
  useEffect(() => {
    void api.nextScheduleRuns().then(setNext, () => undefined);
  }, []);
  return (
    <>
      <p className="lead">{t("Queues start, stop and run an action on their own schedule.")}</p>
      <Group>
        {queues.map((q) => (
          <Row key={q.id} title={displayName(q.name)} hint={q.schedule.enabled ? `${scheduleSummary(q)}${next.find(([id]) => id === q.id)?.[1] ? ` · ${t("next {time}", { time: formatScheduleDateTime(next.find(([id]) => id === q.id)?.[1] ?? "") })}` : ""}` : t("Not scheduled")}>
            <span className={`badge ${q.running ? "badge--accent" : q.schedule.enabled ? "badge--info" : ""}`}>{q.running ? t("Running") : q.schedule.enabled ? t("Scheduled") : t("Manual")}</span>
          </Row>
        ))}
      </Group>
      <button type="button" className="btn btn--primary" onClick={() => useUi.getState().openSheet({ kind: "scheduler" })}>
        <Icon name="scheduler" size={15} /> {t("Open scheduler")}
      </button>
    </>
  );
}

function Advanced({ s }: { s: Settings }) {
  const dataDir = useApp((st) => st.dataDir);
  const date = new Date().toISOString().slice(0, 10);
  const json = [{ name: "JSON", extensions: ["json"] }];
  const exp = async (kind: "list" | "settings" | "diagnostics") => {
    const name = kind === "list" ? `prism-downloads-${date}.json` : kind === "settings" ? `prism-settings-${date}.json` : `prism-diagnostics-${date}.zip`;
    const path = await pickSavePath(name, kind === "diagnostics" ? [{ name: "Zip", extensions: ["zip"] }] : json);
    if (!path) return;
    const job = kind === "list" ? api.exportList(path) : kind === "settings" ? api.exportSettings(path) : api.exportDiagnostics(path);
    if (await attempt(job.then(() => true), t("Export failed"))) toast(t("Exported"), { kind: "success", body: path });
  };
  const imp = async (kind: "list" | "settings") => {
    const path = await pickFile(json);
    if (!path) return;
    if (kind === "list") {
      const n = await attempt(api.importList(path), t("Import failed"));
      if (n !== undefined) toast(t("{count} downloads imported", { count: n }), { kind: "success" });
    } else {
      const st = await attempt(api.importSettings(path), t("Import failed"));
      if (st) {
        useApp.getState().applySettings(st);
        toast(t("Settings imported"), { kind: "success" });
      }
    }
  };
  return (
    <>
      <Group title={t("Backup")}>
        <Row title={t("Download list")} hint={t("All downloads with their state, as JSON")}>
          <div className="inline">
            <button type="button" className="btn btn--sm" onClick={() => exp("list")}>
              <Icon name="export" size={14} /> {t("Export…")}
            </button>
            <button type="button" className="btn btn--sm" onClick={() => imp("list")}>
              <Icon name="import" size={14} /> {t("Import…")}
            </button>
          </div>
        </Row>
        <Row title={t("Settings")}>
          <div className="inline">
            <button type="button" className="btn btn--sm" onClick={() => exp("settings")}>
              <Icon name="export" size={14} /> {t("Export…")}
            </button>
            <button type="button" className="btn btn--sm" onClick={() => imp("settings")}>
              <Icon name="import" size={14} /> {t("Import…")}
            </button>
          </div>
        </Row>
      </Group>
      <Group title={t("Site grabber defaults")}>
        <Row title={t("Link depth")}>
          <NumberField value={s.grabber.defaultDepth} min={0} max={10} label={t("Default depth")} onCommit={(v) => save({ grabber: { defaultDepth: v } })} width={90} />
        </Row>
        <Row title={t("Maximum pages")}>
          <NumberField value={s.grabber.maxPages} min={1} max={100000} label={t("Maximum pages")} onCommit={(v) => save({ grabber: { maxPages: v } })} width={110} />
        </Row>
        <Row title={t("Parallel requests")}>
          <NumberField value={s.grabber.concurrentRequests} min={1} max={32} label={t("Parallel requests")} onCommit={(v) => save({ grabber: { concurrentRequests: v } })} width={90} />
        </Row>
        <Toggle title={t("Respect robots.txt")} value={s.grabber.respectRobots} onChange={(v) => save({ grabber: { respectRobots: v } })} />
      </Group>
      <Group title={t("Troubleshooting")}>
        <Row title={t("Data folder")} hint={dataDir}>
          <button type="button" className="btn btn--sm" onClick={() => void attempt(api.openPath(dataDir))}>
            <Icon name="folder-open" size={14} /> {t("Open")}
          </button>
        </Row>
        <Row title={t("Diagnostics")} hint={t("Logs, settings (passwords removed) and integration status in one zip")}>
          <button type="button" className="btn btn--sm" onClick={() => exp("diagnostics")}>
            <Icon name="export" size={14} /> {t("Export…")}
          </button>
        </Row>
        <Row title={t("Run the welcome guide again")}>
          <button type="button" className="btn btn--sm" onClick={() => save({ onboardingDone: false })}>
            {t("Start")}
          </button>
        </Row>
      </Group>
    </>
  );
}

/** A setting whose value is text to copy: an MCP config, a command. */
function CodeRow({ title, hint, code }: { title: string; hint?: ReactNode; code: string }) {
  const copy = async () => {
    if (await copyText(code)) toast(t("Copied"), { kind: "success", ms: 2200 });
  };
  return (
    <div className="srow srow--code">
      <div className="srow__txt">
        <div className="srow__t1">{title}</div>
        {hint && <div className="srow__t2">{hint}</div>}
        <div className="codebox">
          <pre className="codebox__text">{code}</pre>
          <button type="button" className="btn btn--sm codebox__copy" onClick={() => void copy()}>
            <Icon name="copy" size={14} /> {t("Copy")}
          </button>
        </div>
      </div>
    </div>
  );
}

/** AI agents (MCP) and scripts (the command line) control Prism through its helper program
 *  (prism-native-host), once the user lets them (#232). */
function Automation({ s }: { s: Settings }) {
  const [host, setHost] = useState<string | null>(null);
  useEffect(() => {
    void api.integrationStatus().then(
      (st) => setHost(st.hostPath ?? null),
      () => undefined,
    );
  }, []);
  const path = host || "prism-native-host";
  const mcp = JSON.stringify({ mcpServers: { prism: { command: path, args: ["mcp"] } } }, null, 2).replace(/\[\s+"mcp"\s+\]/, '["mcp"]');
  const examples = [
    "prism-native-host add https://example.com/file.zip --wait",
    "prism-native-host list --status active",
    "prism-native-host limit 2M",
    "prism-native-host help commands",
  ].join("\n");
  return (
    <>
      <Group>
        <Toggle
          title={t("Let AI agents and scripts use Prism")}
          hint={t("They can add downloads, follow them, and pause, resume or take them off the list. Files are never deleted.")}
          value={!!s.automation?.enabled}
          onChange={(v) => save({ automation: { enabled: v } })}
        />
      </Group>
      <Group title={t("AI agents (MCP)")}>
        <CodeRow title={t("MCP server")} hint={t("Add this to your agent's MCP settings (Claude, Cursor, VS Code and other apps with MCP).")} code={mcp} />
        <CodeRow title="Claude Code" code={`claude mcp add prism -- "${path}" mcp`} />
        <Row title={t("What agents can do")} hint={t("Download files, videos and magnet links, follow downloads and wait for them, pause, resume, take them off the list, start queues, set a speed limit and read statistics.")} />
      </Group>
      <Group title={t("Command line")}>
        <CodeRow title={t("Program")} hint={t("Prism's helper program, also used by the browser extension")} code={path} />
        <CodeRow title={t("Examples")} hint={t("Run them with the program's full path, or from its folder.")} code={examples} />
      </Group>
    </>
  );
}

export const SHORTCUTS: [string, string][] = [
  ["Ctrl N", tk("Add URL")],
  ["Ctrl V", tk("Add the copied links")],
  ["Ctrl K / Ctrl F", tk("Search")],
  ["Ctrl A", tk("Select all")],
  ["Space", tk("Pause / resume selected")],
  ["Enter", tk("Open finished file / details")],
  ["Delete", tk("Delete selected (Shift: with files)")],
  ["F2", IS_MAC ? tk("Get Info") : tk("Properties")],
  ["Ctrl C", tk("Copy links of selected")],
  ["Ctrl L", tk("Toggle speed limiter")],
  ["Ctrl ,", tk("Settings")],
  ["Ctrl Shift M", tk("Mini window")],
  ["Ctrl + / Ctrl - / Ctrl 0", tk("Bigger / smaller interface / back to its size")],
  ["↑ ↓ Home End", tk("Move selection (Shift extends)")],
  ["Esc", tk("Close dialog / clear search")],
];

function Shortcuts() {
  return (
    <Group>
      {SHORTCUTS.map(([k, label]) => (
        <Row key={k} title={t(label)}>
          <span className="kbds">
            {keyLabel(k).split(" / ").map((combo) => (
              <span key={combo} className="kbd-combo">
                {combo.split(" ").map((p) => (
                  <span key={p} className="kbd">
                    {p}
                  </span>
                ))}
              </span>
            ))}
          </span>
        </Row>
      ))}
    </Group>
  );
}

function About() {
  const version = useApp((st) => st.version);
  return (
    <div className="about">
      <BrandTile size={72} />
      <h2>Prism</h2>
      <p className="text-secondary">{t("Version {version}", { version })}</p>
      <div className="inline" style={{ justifyContent: "center" }}>
        <button type="button" className="btn" onClick={() => void checkForUpdates(true)}>
          <Icon name="refresh-url" size={15} /> {t("Check for updates")}
        </button>
        <button type="button" className="btn btn--ghost" onClick={() => useUi.getState().openSheet({ kind: "whatsnew" })}>
          <Icon name="star" size={15} /> {t("What's new")}
        </button>
      </div>
      <p className="lead">{t("One beam, many rays. A fast multi-connection download manager with browser integration, video downloading, queues, a scheduler and a site grabber.")}</p>
      <button type="button" className="linkbtn about__star" onClick={() => void openUrl(REPO_URL)}>
        {t("Prism is open source. Star it on GitHub")}
      </button>
      <p className="t-small text-tertiary">{t("Inter and JetBrains Mono are used under the SIL Open Font License. yt-dlp, ffmpeg and librqbit are separate projects under their own licenses.")}</p>
    </div>
  );
}

/** A folder that can be left unset. */
function FolderRow({ title, hint, value, onPick }: { title: string; hint: string; value: string; onPick: (dir: string) => void }) {
  return (
    <Row title={title} hint={value || hint}>
      <div className="folder-row">
        {value && (
          <button type="button" className="btn btn--ghost" onClick={() => onPick("")}>
            {t("Remove")}
          </button>
        )}
        <button type="button" className="btn" onClick={() => void pickFolder(value || undefined).then((p) => p && onPick(p))}>
          <Icon name="folder-open" size={15} /> {t("Change…")}
        </button>
      </div>
    </Row>
  );
}

interface ProxyDraft {
  id: string | null;
  name: string;
  mode: "http" | "socks5";
  address: string;
  username: string;
  password: string;
  onlyListed: boolean;
  onlyForText: string;
  bypassText: string;
  torrents: boolean;
}

const splitHosts = (raw: string) =>
  raw
    .split(/[,\n]+/)
    .map((s) => s.trim())
    .filter(Boolean);

/** Proxy settings with saved HTTP(S) and SOCKS5 profiles. */
function ProxySettings({ s }: { s: Settings }) {
  const save = (patch: DeepPartial<Settings>) => void patchSettings(patch);
  const proxy = s.proxy;
  const profiles = proxy.profiles ?? [];
  const active = activeProfileOf(proxy);
  const isManual = proxy.mode === "http" || proxy.mode === "socks5";
  const [editing, setEditing] = useState<ProxyDraft | null>(null);

  const openNew = () => {
    const mode: "http" | "socks5" = proxy.mode === "http" ? "http" : "socks5";
    setEditing({
      id: null,
      name: `${mode === "http" ? "HTTP(S)" : "SOCKS5"} ${profiles.length + 1}`,
      mode,
      address: "",
      username: "",
      password: "",
      onlyListed: false,
      onlyForText: "",
      bypassText: "",
      torrents: false,
    });
  };

  const openSaveCurrent = () => {
    const mode: "http" | "socks5" = proxy.mode === "http" ? "http" : "socks5";
    setEditing({
      id: null,
      name: `${mode === "http" ? "HTTP(S)" : "SOCKS5"} ${profiles.length + 1}`,
      mode,
      address: proxy.address,
      username: proxy.username,
      password: proxy.password,
      onlyListed: !!proxy.onlyListed,
      onlyForText: (proxy.onlyFor ?? []).join(", "),
      bypassText: proxy.bypass.join(", "),
      torrents: mode === "socks5" ? !!proxy.torrents : false,
    });
  };

  const openEdit = (p: (typeof profiles)[number]) => {
    setEditing({
      id: p.id,
      name: p.name,
      mode: p.mode,
      address: p.address,
      username: p.username,
      password: p.password,
      onlyListed: !!p.onlyListed,
      onlyForText: (p.onlyFor ?? []).join(", "),
      bypassText: p.bypass.join(", "),
      torrents: !!p.torrents,
    });
  };

  const saveDraft = () => {
    if (!editing) return;
    const fields = {
      name: editing.name.trim(),
      mode: editing.mode,
      address: editing.address.trim(),
      username: editing.username,
      password: editing.password,
      onlyListed: editing.onlyListed,
      onlyFor: splitHosts(editing.onlyForText),
      bypass: splitHosts(editing.bypassText),
      torrents: editing.mode === "socks5" ? editing.torrents : false,
    };
    if (editing.id === null) {
      const { profile, patch } = createProfile(proxy, { mode: fields.mode, name: fields.name });
      const nextProxy = { ...proxy, ...patch };
      const updated = updateProfilePatch(nextProxy, profile.id, fields);
      save({ proxy: updated ?? patch });
    } else {
      const updated = updateProfilePatch(proxy, editing.id, fields);
      if (updated) {
        const saved = updated.profiles?.find((p) => p.id === editing.id);
        save({ proxy: saved ? { ...updated, ...applyProfilePatch(saved) } : updated });
      }
    }
    setEditing(null);
  };

  const modeRow = (
    <Row title={t("Proxy")}>
      <Segmented
        size="sm"
        label={t("Proxy mode")}
        value={proxy.mode}
        onChange={(v) => {
          const clearActive = (v === "http" || v === "socks5") && active && active.mode !== v;
          save({ proxy: clearActive ? { mode: v, activeProfile: "" } : { mode: v } });
        }}
        options={[
          { value: "none", label: t("None") },
          { value: "system", label: t("System") },
          { value: "http", label: "HTTP(S)" },
          { value: "socks5", label: "SOCKS5" },
        ]}
      />
    </Row>
  );

  return (
    <>
      <Group>{modeRow}</Group>

      <Group>
        <div className="proxy-profiles__head">
          <span className="proxy-profiles__title">{t("Profiles")}</span>
          <div className="proxy-profiles__actions">
            {isManual && proxy.address.trim() && !active && (
              <button type="button" className="btn btn--sm btn--ghost" onClick={openSaveCurrent}>
                {t("Save current")}
              </button>
            )}
            <button type="button" className="btn btn--sm" onClick={openNew}>
              <Icon name="plus" size={14} strokeWidth={2.2} /> {t("New profile")}
            </button>
          </div>
        </div>
        {profiles.length === 0 ? (
          <p className="hint proxy-profiles__empty">{t("Save multiple HTTP(S) or SOCKS5 setups to switch between them quickly.")}</p>
        ) : (
          <div className="proxy-profiles" role="list" aria-label={t("Profiles")}>
            {profiles.map((p) => {
              const on = active?.id === p.id;
              return (
                <div
                  key={p.id}
                  role="listitem"
                  tabIndex={0}
                  className={`proxy-profile${on ? " is-active" : ""}`}
                  onClick={() => save({ proxy: applyProfilePatch(p) })}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      save({ proxy: applyProfilePatch(p) });
                    }
                  }}
                >
                  <span className="proxy-profile__check" aria-hidden="true">
                    {on && <Icon name="check" size={14} strokeWidth={2.4} />}
                  </span>
                  <span className="proxy-profile__name">{p.name.trim() || t("Untitled profile")}</span>
                  <span className="proxy-profile__badge">{p.mode === "http" ? "HTTP(S)" : "SOCKS5"}</span>
                  <span className="proxy-profile__addr mono">{p.address.trim() || "—"}</span>
                  {p.onlyListed && <span className="proxy-profile__tag">{t("Only listed sites")}</span>}
                  {p.mode === "socks5" && p.torrents && <span className="proxy-profile__tag">{t("Torrents")}</span>}
                  <div className="proxy-profile__row-actions">
                    <button
                      type="button"
                      className="btn btn--icon btn--ghost"
                      aria-label={t("Edit profile")}
                      data-tip={t("Edit profile")}
                      onClick={(e) => {
                        e.stopPropagation();
                        openEdit(p);
                      }}
                    >
                      <Icon name="rename" size={14} />
                    </button>
                    <button
                      type="button"
                      className="btn btn--icon btn--ghost"
                      aria-label={t("Duplicate profile")}
                      data-tip={t("Duplicate profile")}
                      onClick={(e) => {
                        e.stopPropagation();
                        const patch = duplicateProfile(proxy, p.id, t("Copy"));
                        if (patch) save({ proxy: patch });
                      }}
                    >
                      <Icon name="copy" size={14} />
                    </button>
                    <button
                      type="button"
                      className="btn btn--icon btn--ghost"
                      aria-label={t("Delete profile")}
                      data-tip={t("Delete profile")}
                      onClick={(e) => {
                        e.stopPropagation();
                        if (editing?.id === p.id) setEditing(null);
                        save({ proxy: deleteProfilePatch(proxy, p.id) });
                      }}
                    >
                      <Icon name="delete" size={14} />
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </Group>

      {editing && (
        <Group title={t("Profile details")}>
          <Row title={t("Profile name")}>
            <TextField value={editing.name} onChange={(v) => setEditing({ ...editing, name: v })} label={t("Profile name")} placeholder={t("Untitled profile")} autoFocus />
          </Row>
          <Row title={t("Protocol")}>
            <Segmented
              size="sm"
              label={t("Protocol")}
              value={editing.mode}
              onChange={(v) => setEditing({ ...editing, mode: v, torrents: v === "socks5" ? editing.torrents : false })}
              options={[
                { value: "http", label: "HTTP(S)" },
                { value: "socks5", label: "SOCKS5" },
              ]}
            />
          </Row>
          <Row title={t("Address")}>
            <TextField value={editing.address} onChange={(v) => setEditing({ ...editing, address: v })} label={t("Proxy address")} mono placeholder="127.0.0.1:8080" />
          </Row>
          <Row title={t("User name")}>
            <TextField value={editing.username} onChange={(v) => setEditing({ ...editing, username: v })} label={t("Proxy user name")} />
          </Row>
          <Row title={t("Password")}>
            <TextField value={editing.password} onChange={(v) => setEditing({ ...editing, password: v })} label={t("Proxy password")} type="password" />
          </Row>
          <Row title={t("Use the proxy for")}>
            <Segmented
              size="sm"
              label={t("Use the proxy for")}
              value={editing.onlyListed ? "listed" : "all"}
              onChange={(v) => setEditing({ ...editing, onlyListed: v === "listed" })}
              options={[
                { value: "all", label: t("All sites") },
                { value: "listed", label: t("Only listed sites") },
              ]}
            />
          </Row>
          {editing.onlyListed && (
            <Row title={t("Sites that use the proxy")} hint={t("An address covers its subdomains too. With nothing listed, all sites use the proxy")} align="start">
              <textarea
                className="textarea"
                aria-label={t("Sites that use the proxy")}
                rows={3}
                placeholder="youtube.com, example.org"
                spellCheck={false}
                value={editing.onlyForText}
                onChange={(e) => setEditing({ ...editing, onlyForText: e.target.value })}
              />
            </Row>
          )}
          <Row title={t("Bypass for")} hint={t("Hosts that connect directly")} align="start">
            <textarea
              className="textarea"
              aria-label={t("Proxy bypass")}
              rows={2}
              placeholder="localhost, *.lan"
              spellCheck={false}
              value={editing.bypassText}
              onChange={(e) => setEditing({ ...editing, bypassText: e.target.value })}
            />
          </Row>
          {editing.mode === "socks5" && (
            <Toggle title={t("Use it for torrents too")} hint={t("Connections to peers go through it. Takes effect after a restart.")} value={editing.torrents} onChange={(v) => setEditing({ ...editing, torrents: v })} />
          )}
          <div className="proxy-form__foot">
            <button type="button" className="btn btn--sm btn--ghost" onClick={() => setEditing(null)}>
              {t("Cancel")}
            </button>
            <button type="button" className="btn btn--sm btn--primary" onClick={saveDraft}>
              {t("Save")}
            </button>
          </div>
        </Group>
      )}
    </>
  );
}
