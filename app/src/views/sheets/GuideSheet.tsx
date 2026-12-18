import { AnimatePresence, motion } from "motion/react";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { LanguageGlobe } from "../../components/LanguageGlobe";
import { Modal } from "../../components/Modal";
import { Row, Segmented, Select, Switch } from "../../components/Controls";
import { Icon, type IconName } from "../../design/icons";
import { type DeepPartial, patchSettings } from "../../lib/actions";
import { api } from "../../lib/api";
import { getLocale, LANGUAGES, t, tk } from "../../lib/i18n";
import { IS_MAC } from "../../lib/platform";
import { applyAppearance, useApp } from "../../lib/store";
import type { Settings } from "../../lib/types";
import { attempt, toast, useUi } from "../../lib/ui";
import { pickFolder } from "../../lib/win";
import { UI_SCALES } from "../../lib/zoom";
import { SIDEBAR_SECTIONS } from "../Sidebar";
import { TOOLBAR_TOOLS } from "../Toolbar";
import { ACCENTS } from "./SettingsSheet";

type StepId = "start" | "language" | "look" | "layout" | "downloads" | "windows" | "review";

const STEPS: { id: StepId; label: string; icon: IconName }[] = [
  { id: "start", label: tk("Start"), icon: "star" },
  { id: "language", label: tk("Language"), icon: "globe" },
  { id: "look", label: tk("Look"), icon: "sun" },
  { id: "layout", label: tk("Layout"), icon: "sidebar" },
  { id: "downloads", label: tk("Downloads"), icon: "download" },
  { id: "windows", label: tk("Windows & sounds"), icon: "bell" },
  { id: "review", label: tk("Save"), icon: "check" },
];

/** What the guide works on: the settings, and whether the details pane is open (kept apart). */
interface Draft {
  s: Settings;
  details: boolean;
}

type Patch = DeepPartial<Settings>;

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function merge<T>(base: T, patch: unknown): T {
  if (!isObject(patch) || !isObject(base)) return patch as T;
  const out: Record<string, unknown> = { ...base };
  for (const [k, v] of Object.entries(patch)) out[k] = isObject(v) && isObject(out[k]) ? merge(out[k], v) : v;
  return out as T;
}

/** Only what changed, as a patch for the core (lists compare by their content). */
export function diff(before: unknown, after: unknown): Record<string, unknown> | undefined {
  if (!isObject(before) || !isObject(after)) return undefined;
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(after)) {
    const was = before[k];
    if (isObject(v) && isObject(was)) {
      const d = diff(was, v);
      if (d) out[k] = d;
    } else if (JSON.stringify(v) !== JSON.stringify(was)) out[k] = v;
  }
  return Object.keys(out).length ? out : undefined;
}

// ---- the three ready-made setups ------------------------------------------------------------------

type PresetId = "simple" | "balanced" | "power";

const ALL_TOOLS = TOOLBAR_TOOLS.map(([id]) => id as string);

const PRESETS: { id: PresetId; title: string; text: string; patch: Patch; details: boolean }[] = [
  {
    id: "simple",
    title: tk("Simple"),
    text: tk("Just your downloads and the buttons you need. Calm and clear."),
    patch: {
      appearance: { density: "comfortable", compactView: false, showCategories: true, hiddenTools: ALL_TOOLS.filter((id) => id !== "mini"), hiddenSidebar: ["queues", "grabber"] },
      general: { showProgressWindow: false },
    },
    details: false,
  },
  {
    id: "balanced",
    title: tk("Balanced"),
    text: tk("Prism as it comes: everything at hand, nothing in the way."),
    patch: { appearance: { density: "comfortable", compactView: false, showCategories: true, hiddenTools: [], hiddenSidebar: [] } },
    details: true,
  },
  {
    id: "power",
    title: tk("Power user"),
    text: tk("A dense list with the details open, 16 connections per file, and downloads that continue when Prism starts."),
    patch: {
      appearance: { density: "compact", compactView: false, showCategories: true, hiddenTools: [], hiddenSidebar: [] },
      downloads: { defaultConnections: 16, continueOnStart: true },
      general: { skipDialogForCategorized: true },
    },
    details: true,
  },
];

/** Which preset the draft looks like now, if any. */
function presetOf(d: Draft): PresetId | null {
  for (const p of PRESETS) {
    const applied = merge(d.s, p.patch);
    if (p.details === d.details && !diff(d.s, applied)) return p.id;
  }
  return null;
}

// ---- the guide -----------------------------------------------------------------------------------

/**
 * The setup guide (Settings › General, and offered once to new users): the main settings one
 * step at a time. Nothing is saved until Save; the look changes live while it's open, and goes
 * back on Cancel.
 */
export function GuideSheet({ onClose }: { onClose: () => void }) {
  const current = useApp((s) => s.settings);
  const [before] = useState<Draft | null>(() => (current ? { s: structuredClone(current), details: useUi.getState().bottomOpen } : null));
  const [draft, setDraft] = useState<Draft | null>(before);
  const [step, setStep] = useState(0);
  const [seen, setSeen] = useState(1);
  const [leaving, setLeaving] = useState(false);
  const [saving, setSaving] = useState(false);
  const saved = useRef(false);
  const dir = useRef(1);

  // The look follows the draft while the guide is open, and the saved settings again after it.
  useEffect(() => {
    if (draft) applyAppearance(draft.s);
  }, [draft]);
  useEffect(
    () => () => {
      if (saved.current) return;
      const s = useApp.getState().settings;
      if (s) applyAppearance(s);
    },
    [],
  );

  const changes = useMemo(() => (before && draft ? diff(before.s, draft.s) : undefined), [before, draft]);
  const dirty = !!changes || (!!before && !!draft && before.details !== draft.details);
  if (!draft || !before) return null;

  const set = (patch: Patch) => setDraft((d) => (d ? { ...d, s: merge(d.s, patch) } : d));
  const go = (i: number) => {
    dir.current = i > step ? 1 : -1;
    setStep(i);
    setSeen((n) => Math.max(n, i + 1));
  };
  const cancel = () => (dirty ? setLeaving(true) : onClose());
  const save = async () => {
    setSaving(true);
    if (changes) {
      const ok = await patchSettings(changes as Patch);
      if (!ok) {
        setSaving(false);
        return;
      }
      const auto = (changes.general as Record<string, unknown> | undefined)?.launchAtStartup;
      if (typeof auto === "boolean") await attempt(api.setAutostart(auto), t("Could not change autostart"));
    }
    if (draft.details !== before.details) useUi.getState().setBottom({ bottomOpen: draft.details });
    saved.current = true;
    toast(t("Settings saved"), { ms: 1800 });
    onClose();
  };

  const id = STEPS[step].id;
  const last = step === STEPS.length - 1;
  return (
    <Modal
      open
      onClose={cancel}
      variant="sheet"
      width={900}
      height={660}
      title={t("Setup guide")}
      icon={<Icon name="star" size={18} className="text-accent" />}
      className="sheet--guide"
      footer={
        <>
          <button type="button" className="btn btn--ghost" onClick={cancel}>
            {t("Cancel")}
          </button>
          <span className="spacer" />
          <span className="guide__count t-small text-tertiary tnum">{t("Step {step} of {count}", { step: step + 1, count: STEPS.length })}</span>
          {step > 0 && (
            <button type="button" className="btn btn--ghost" onClick={() => go(step - 1)}>
              {t("Back")}
            </button>
          )}
          {!last && (
            <button type="button" className="btn" onClick={() => go(STEPS.length - 1)} disabled={step === STEPS.length - 2}>
              {t("Skip to the end")}
            </button>
          )}
          {last ? (
            <button type="button" className="btn btn--primary" onClick={() => void save()} disabled={saving} data-autofocus>
              <Icon name="check" size={15} /> {t("Save")}
            </button>
          ) : (
            <button type="button" className="btn btn--primary" onClick={() => go(step + 1)} data-autofocus>
              {t("Next")} <Icon name="arrow-right" size={15} className="flip-rtl" />
            </button>
          )}
        </>
      }
    >
      <div className="guide">
        <nav className="guide__nav" aria-label={t("Steps")}>
          {STEPS.map((x, i) => (
            <button key={x.id} type="button" className={`guide__step${i === step ? " on" : ""}${i < seen && i !== step ? " seen" : ""}`} aria-current={i === step ? "step" : undefined} onClick={() => go(i)}>
              <span className="guide__dot">{i < step ? <Icon name="check" size={12} strokeWidth={2.5} /> : <Icon name={x.icon} size={13} />}</span>
              <span>{t(x.label)}</span>
            </button>
          ))}
        </nav>
        <div className="guide__body">
          <AnimatePresence mode="wait" initial={false} custom={dir.current}>
            <motion.div
              key={id}
              className="guide__page"
              custom={dir.current}
              initial={{ opacity: 0, x: 18 * dir.current }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: -18 * dir.current }}
              transition={{ duration: 0.2, ease: [0.16, 1, 0.3, 1] }}
            >
              {id === "start" && <Start draft={draft} onPreset={(p) => setDraft((d) => (d ? { s: merge(d.s, p.patch), details: p.details } : d))} />}
              {id === "language" && <Language draft={draft} set={set} />}
              {id === "look" && <Look draft={draft} set={set} />}
              {id === "layout" && <Layout draft={draft} set={set} setDetails={(v) => setDraft((d) => (d ? { ...d, details: v } : d))} />}
              {id === "downloads" && <Downloads draft={draft} set={set} />}
              {id === "windows" && <Windows draft={draft} set={set} />}
              {id === "review" && <Review before={before} draft={draft} onEdit={go} />}
            </motion.div>
          </AnimatePresence>
        </div>
      </div>
      <Modal
        open={leaving}
        onClose={() => setLeaving(false)}
        title={t("Leave without saving?")}
        width={420}
        footer={
          <>
            <span className="spacer" />
            <button type="button" className="btn btn--ghost" onClick={() => setLeaving(false)}>
              {t("Keep going")}
            </button>
            <button type="button" className="btn btn--danger" onClick={onClose}>
              {t("Discard changes")}
            </button>
          </>
        }
      >
        <p className="guide__confirm">{t("What you picked in the guide won’t be saved. Your settings stay as they were.")}</p>
      </Modal>
    </Modal>
  );
}

function Head({ title, text }: { title: string; text: string }) {
  return (
    <header className="guide__head">
      <h2>{title}</h2>
      <p>{text}</p>
    </header>
  );
}

function Card({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <div className="group">
      {title && <div className="group__t">{title}</div>}
      <div className="card">{children}</div>
    </div>
  );
}

const Toggle = ({ title, hint, value, onChange }: { title: string; hint?: string; value: boolean; onChange: (v: boolean) => void }) => (
  <Row title={title} hint={hint}>
    <Switch checked={value} label={title} onChange={onChange} />
  </Row>
);

// ---- a small picture of the main window ------------------------------------------------------------

/** The main window in miniature, as the layout settings would make it. */
export function LayoutMock({ a, details, className }: { a: Settings["appearance"]; details: boolean; className?: string }) {
  const tools = ALL_TOOLS.filter((id) => !(a.hiddenTools ?? []).includes(id)).length;
  const sections = SIDEBAR_SECTIONS.filter(([id]) => !(a.hiddenSidebar ?? []).includes(id)).length;
  const compact = a.compactView;
  const rows = a.density === "compact" ? 9 : 6;
  return (
    <div className={`lmock${compact ? " is-compact" : ""}${a.density === "compact" ? " is-dense" : ""} ${className ?? ""}`} aria-hidden>
      {!compact && (
        <span className="lmock__side">
          <i className="on" />
          <i />
          <i />
          {a.showCategories && (
            <>
              <b />
              <i className="c1" />
              <i className="c2" />
              <i className="c3" />
            </>
          )}
          {Array.from({ length: sections }, (_, i) => (
            <span key={i} className="lmock__sec">
              <b />
              <i />
            </span>
          ))}
        </span>
      )}
      <span className="lmock__main">
        <span className="lmock__bar">
          <i className="add" />
          <i />
          <i />
          {Array.from({ length: Math.min(tools, 10) }, (_, i) => (
            <i key={i} className="tool" />
          ))}
          <span className="lmock__search" />
        </span>
        <span className="lmock__rows">
          {Array.from({ length: rows }, (_, i) => (
            <span key={i} className="lmock__row">
              <i className="ico" />
              <i className="name" style={{ width: `${38 + ((i * 17) % 30)}%` }} />
              <i className="prog" style={{ ["--p" as string]: `${[100, 64, 100, 22, 100, 87, 100, 45, 100][i]}%` }} />
            </span>
          ))}
        </span>
        {details && !compact && (
          <span className="lmock__details">
            <i />
            <i />
            <i />
          </span>
        )}
      </span>
    </div>
  );
}

// ---- steps -----------------------------------------------------------------------------------------

function Start({ draft, onPreset }: { draft: Draft; onPreset: (p: (typeof PRESETS)[number]) => void }) {
  const on = presetOf(draft);
  return (
    <>
      <Head title={t("Set Prism up your way")} text={t("Pick a starting point, then change what you like on the next steps. Nothing is saved until the end, and Cancel puts everything back.")} />
      <div className="gpresets" role="radiogroup" aria-label={t("Starting point")}>
        {PRESETS.map((p) => {
          const a = merge(draft.s, p.patch).appearance;
          return (
            <button key={p.id} type="button" role="radio" aria-checked={on === p.id} className={`gpreset${on === p.id ? " on" : ""}`} onClick={() => onPreset(p)}>
              <LayoutMock a={a} details={p.details} />
              <span className="gpreset__txt">
                <b>
                  {t(p.title)}
                  {p.id === "balanced" && <span className="badge badge--accent">{t("Default")}</span>}
                </b>
                <span>{t(p.text)}</span>
              </span>
              <span className="gpreset__check" aria-hidden>
                {on === p.id && <Icon name="check" size={12} strokeWidth={2.5} />}
              </span>
            </button>
          );
        })}
      </div>
      <p className="guide__note t-small text-tertiary">
        <Icon name="info" size={13} /> {t("A starting point changes the layout only (and, for Power user, a few download settings). Your language, colours and folders stay.")}
      </p>
    </>
  );
}

function Language({ draft, set }: { draft: Draft; set: (p: Patch) => void }) {
  const code = draft.s.general.language;
  const name = LANGUAGES.find((l) => l.code === code)?.name;
  return (
    <>
      <Head title={t("Language")} text={t("Turn the dial, scroll or use the arrow keys. Prism switches to the new language when you save.")} />
      <div className="card glang">
        <LanguageGlobe value={code} onChange={(v) => set({ general: { language: v } })} />
        <p className="guide__note t-small text-tertiary">
          <Icon name="globe" size={13} /> {code ? t("Prism will speak {language}.", { language: name ?? code }) : t("Prism follows your system’s language.")}
        </p>
      </div>
    </>
  );
}

function Look({ draft, set }: { draft: Draft; set: (p: Patch) => void }) {
  const a = draft.s.appearance;
  const light = document.documentElement.dataset.theme === "light";
  const themes = [
    ["light", t("Light"), "pv-light"],
    ["dark", t("Dark"), "pv-dark"],
    ["system", t("Match system"), "pv-sys"],
  ] as const;
  return (
    <>
      <Head title={t("Look")} text={t("Prism changes as you pick, so you can see it right away.")} />
      <Card title={t("Theme")}>
        <div className="themes">
          {themes.map(([v, label, cls]) => (
            <button key={v} type="button" className={`tcard${a.theme === v ? " on" : ""}`} aria-pressed={a.theme === v} onClick={() => set({ appearance: { theme: v } })}>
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
      </Card>
      <Card title={t("Accent colour")}>
        <div className="accents guide__accents">
          {ACCENTS.map(([aid, label, dark, lightC]) => {
            const on = (a.accent || "prism") === aid;
            return (
              <button key={aid} type="button" className={`sw${on ? " on" : ""}`} aria-pressed={on} style={{ ["--c" as string]: light ? lightC : dark }} onClick={() => set({ appearance: { accent: aid } })}>
                <b>{on && <Icon name="check" size={16} strokeWidth={2.5} />}</b>
                {t(label)}
              </button>
            );
          })}
          {a.accent === "custom" && (
            <button type="button" className="sw on" aria-pressed style={{ ["--c" as string]: a.customAccent ?? "#6461f2" }}>
              <b>
                <Icon name="check" size={16} strokeWidth={2.5} />
              </b>
              {t("Custom")}
            </button>
          )}
          <p className="accents__note">{t("Any colour of your own is in Settings › Appearance.")}</p>
        </div>
      </Card>
      <Card>
        <Toggle title={t("Lightweight mode")} hint={t("For older graphics cards and slow PCs: no glass, shadows or animations")} value={!!a.lightweight} onChange={(v) => set({ appearance: { lightweight: v } })} />
        {!a.lightweight && <Toggle title={t("Liquid glass")} hint={t("Frosted, translucent sidebar & toolbars")} value={!a.reduceTransparency} onChange={(v) => set({ appearance: { reduceTransparency: !v } })} />}
        <Row title={t("Motion")}>
          <Segmented
            size="sm"
            label={t("Motion")}
            disabled={!!a.lightweight}
            value={a.lightweight ? "reduced" : a.motion}
            onChange={(v) => set({ appearance: { motion: v } })}
            options={[
              { value: "system", label: t("System") },
              { value: "full", label: t("Full") },
              { value: "reduced", label: t("Reduced") },
            ]}
          />
        </Row>
      </Card>
    </>
  );
}

function Layout({ draft, set, setDetails }: { draft: Draft; set: (p: Patch) => void; setDetails: (v: boolean) => void }) {
  const a = draft.s.appearance;
  const hiddenTools = a.hiddenTools ?? [];
  const hiddenSidebar = a.hiddenSidebar ?? [];
  return (
    <>
      <Head title={t("Layout")} text={t("Show what you use and hide the rest. The picture shows the main window as it will look.")} />
      <div className="glayout">
        <div className="glayout__pic">
          <LayoutMock a={a} details={draft.details} className="lmock--big" />
        </div>
        <div className="glayout__opts">
          <Card>
            <Row title={t("Interface size")}>
              <Select
                label={t("Interface size")}
                value={a.uiScale ?? 100}
                onChange={(v) => set({ appearance: { uiScale: v } })}
                options={UI_SCALES.map((n) => ({ value: n as number, label: new Intl.NumberFormat(getLocale(), { style: "percent" }).format(n / 100) }))}
                width={100}
              />
            </Row>
            <Row title={t("Row density")}>
              <Segmented
                size="sm"
                label={t("Row density")}
                value={a.density}
                onChange={(v) => set({ appearance: { density: v } })}
                options={[
                  { value: "comfortable", label: t("Comfortable") },
                  { value: "compact", label: t("Compact") },
                ]}
              />
            </Row>
            <Toggle title={t("Compact view")} hint={t("Just the download list, without the sidebar, details pane and tips")} value={a.compactView} onChange={(v) => set({ appearance: { compactView: v } })} />
            {!a.compactView && <Toggle title={t("Details pane")} value={draft.details} onChange={setDetails} />}
            <Toggle title={t("Show categories")} value={a.showCategories} onChange={(v) => set({ appearance: { showCategories: v } })} />
          </Card>
        </div>
      </div>
      {!a.compactView && (
        <Card title={t("Sidebar sections")}>
          <div className="gchips">
            {SIDEBAR_SECTIONS.map(([sid, label, icon]) => {
              const on = !hiddenSidebar.includes(sid);
              return (
                <button key={sid} type="button" className={`gchip${on ? " on" : ""}`} aria-pressed={on} onClick={() => set({ appearance: { hiddenSidebar: on ? [...hiddenSidebar, sid] : hiddenSidebar.filter((x) => x !== sid) } })}>
                  <Icon name={icon} size={14} /> {t(label)}
                </button>
              );
            })}
          </div>
        </Card>
      )}
      <Card title={t("Toolbar buttons")}>
        <div className="gchips">
          {TOOLBAR_TOOLS.map(([tid, label, icon]) => {
            const on = !hiddenTools.includes(tid);
            return (
              <button key={tid} type="button" className={`gchip${on ? " on" : ""}`} aria-pressed={on} onClick={() => set({ appearance: { hiddenTools: on ? [...hiddenTools, tid] : hiddenTools.filter((x) => x !== tid) } })}>
                <Icon name={icon} size={14} /> {t(label)}
              </button>
            );
          })}
        </div>
      </Card>
    </>
  );
}

const CONNECTIONS = [4, 8, 16, 32] as const;

function Downloads({ draft, set }: { draft: Draft; set: (p: Patch) => void }) {
  const d = draft.s.downloads;
  const conn = CONNECTIONS.includes(d.defaultConnections as (typeof CONNECTIONS)[number]) ? String(d.defaultConnections) : "other";
  return (
    <>
      <Head title={t("Downloads")} text={t("Where files go and how Prism fetches them.")} />
      <Card>
        <Row title={t("Default folder")} hint={d.defaultDir}>
          <button type="button" className="btn" onClick={() => void pickFolder(d.defaultDir).then((p) => p && set({ downloads: { defaultDir: p } }))}>
            <Icon name="folder-open" size={15} /> {t("Change…")}
          </button>
        </Row>
        <Toggle title={t("Sort into category folders")} hint={t("Video → Downloads\\Video, Programs → Downloads\\Programs …")} value={d.useCategoryFolders} onChange={(v) => set({ downloads: { useCategoryFolders: v } })} />
        <Row title={t("When the file already exists")}>
          <Select
            label={t("When the file already exists")}
            value={d.conflict}
            onChange={(v) => set({ downloads: { conflict: v } })}
            options={[
              { value: "ask", label: t("Ask me") },
              { value: "rename", label: t("Rename the new file") },
              { value: "overwrite", label: t("Overwrite") },
            ]}
            width={200}
          />
        </Row>
      </Card>
      <Card>
        <Row title={t("Connections per download")} hint={t("More connections are faster on most servers; some allow only a few")}>
          <Segmented
            size="sm"
            label={t("Connections per download")}
            value={conn}
            onChange={(v) => v !== "other" && set({ downloads: { defaultConnections: Number(v), maxConnections: Math.max(d.maxConnections, Number(v)) } })}
            options={[...CONNECTIONS.map((n) => ({ value: String(n), label: String(n) })), ...(conn === "other" ? [{ value: "other", label: String(d.defaultConnections) }] : [])]}
          />
        </Row>
        <Row title={t("Downloads at once")}>
          <Segmented
            size="sm"
            label={t("Downloads at once")}
            value={String([0, 1, 3, 5].includes(d.maxSimultaneous) ? d.maxSimultaneous : "other")}
            onChange={(v) => v !== "other" && set({ downloads: { maxSimultaneous: Number(v) } })}
            options={[
              { value: "1", label: "1" },
              { value: "3", label: "3" },
              { value: "5", label: "5" },
              { value: "0", label: t("No limit") },
              ...([0, 1, 3, 5].includes(d.maxSimultaneous) ? [] : [{ value: "other", label: String(d.maxSimultaneous) }]),
            ]}
          />
        </Row>
        <Toggle title={t("Start downloads automatically")} value={d.autoStart} onChange={(v) => set({ downloads: { autoStart: v } })} />
        <Toggle title={t("Continue downloads when Prism starts")} hint={t("What was downloading or waiting in a queue when Prism closed starts again")} value={d.continueOnStart ?? false} onChange={(v) => set({ downloads: { continueOnStart: v } })} />
      </Card>
      <Card title={t("When a download finishes")}>
        <Toggle title={t("Extract archives when they finish")} hint={t("ZIP, 7z, RAR and tar files go into a new folder named after the archive, next to it.")} value={draft.s.archives?.autoExtract ?? false} onChange={(v) => set({ archives: { autoExtract: v } })} />
        <Toggle
          title={t("Open finished files")}
          hint={t("Opens {types} files with their app. Settings › Downloads can add other types.", { types: (d.openTypes?.length ? d.openTypes : ["pdf"]).map((x) => x.toUpperCase()).join(", ") })}
          value={d.openWhenFinished ?? false}
          onChange={(v) => set({ downloads: { openWhenFinished: v } })}
        />
      </Card>
    </>
  );
}

function Windows({ draft, set }: { draft: Draft; set: (p: Patch) => void }) {
  const g = draft.s.general;
  const mac = IS_MAC;
  return (
    <>
      <Head title={t("Windows & sounds")} text={t("What pops up while you download, and how Prism starts.")} />
      <Card>
        <Toggle title={t("Show the Download File dialog")} hint={t("Off = new downloads start immediately with default settings")} value={g.showCaptureDialog} onChange={(v) => set({ general: { showCaptureDialog: v } })} />
        {g.showCaptureDialog && (
          <Toggle title={t("Skip it for files with a category")} hint={t("Videos, music, documents… start right away in their category's folder; other files still ask")} value={g.skipDialogForCategorized} onChange={(v) => set({ general: { skipDialogForCategorized: v } })} />
        )}
        <Toggle title={t("Open a progress window for new downloads")} value={g.showProgressWindow} onChange={(v) => set({ general: { showProgressWindow: v } })} />
        <Toggle title={t("Show the completion dialog")} value={g.showCompletionDialog} onChange={(v) => set({ general: { showCompletionDialog: v } })} />
        <Toggle title={t("Play a sound when a download finishes")} value={draft.s.sounds.enabled && draft.s.sounds.onComplete} onChange={(v) => set({ sounds: v ? { enabled: true, onComplete: true } : { onComplete: false } })} />
      </Card>
      <Card>
        <Toggle title={t("Launch at startup")} hint={mac ? t("Opens at login and waits in the menu bar") : t("Start with Windows, minimized to the tray")} value={g.launchAtStartup} onChange={(v) => set({ general: { launchAtStartup: v } })} />
        <Toggle
          title={mac ? t("Close button keeps Prism in the menu bar") : t("Close button hides to the tray")}
          hint={mac ? t("Downloads keep running; quit from the menu bar icon") : t("Downloads keep running; quit from the tray menu")}
          value={g.closeToTray}
          onChange={(v) => set({ general: { closeToTray: v } })}
        />
        <Toggle title={t("Watch the clipboard for links")} value={draft.s.clipboard.monitor} onChange={(v) => set({ clipboard: { monitor: v } })} />
        <Toggle
          title={t("Show announcements")}
          hint={t("Now and then, news from Prism's authors, like a new community or a survey. Prism downloads one small file from GitHub for them and sends nothing about you.")}
          value={draft.s.announcements?.enabled ?? true}
          onChange={(v) => set({ announcements: { enabled: v } })}
        />
      </Card>
    </>
  );
}

// ---- the last step: what changes -----------------------------------------------------------------------

type Line = { label: string; from: string; to: string; step: number };

const onOff = (v: unknown) => (v ? t("On") : t("Off"));

function describe(before: Draft, draft: Draft): Line[] {
  const a = before.s;
  const b = draft.s;
  const lines: Line[] = [];
  const add = (step: StepId, label: string, x: unknown, y: unknown, show: (v: never) => string = (v) => String(v)) => {
    if (JSON.stringify(x) === JSON.stringify(y)) return;
    lines.push({ label, from: show(x as never), to: show(y as never), step: STEPS.findIndex((s) => s.id === step) });
  };
  const lang = (c: string) => (c ? (LANGUAGES.find((l) => l.code === c)?.name ?? c) : t("Same as the system"));
  const theme = (v: string) => (v === "light" ? t("Light") : v === "dark" ? t("Dark") : t("Match system"));
  const accent = (v: string) => (v === "custom" ? t("Custom") : t(ACCENTS.find(([id]) => id === (v || "prism"))?.[1] ?? "Prism"));
  const hidden = (list: string[] | undefined) => (list?.length ? t("{count} hidden", { count: list.length }) : t("All shown"));
  const percent = (n: number | undefined) => new Intl.NumberFormat(getLocale(), { style: "percent" }).format((n ?? 100) / 100);
  add("language", t("Language"), a.general.language, b.general.language, lang);
  add("look", t("Theme"), a.appearance.theme, b.appearance.theme, theme);
  add("look", t("Accent colour"), a.appearance.accent, b.appearance.accent, accent);
  add("look", t("Lightweight mode"), !!a.appearance.lightweight, !!b.appearance.lightweight, onOff);
  add("look", t("Liquid glass"), !a.appearance.reduceTransparency, !b.appearance.reduceTransparency, onOff);
  add("look", t("Motion"), a.appearance.motion, b.appearance.motion, (v: string) => (v === "full" ? t("Full") : v === "reduced" ? t("Reduced") : t("System")));
  add("layout", t("Interface size"), a.appearance.uiScale ?? 100, b.appearance.uiScale ?? 100, percent);
  add("layout", t("Row density"), a.appearance.density, b.appearance.density, (v: string) => (v === "compact" ? t("Compact") : t("Comfortable")));
  add("layout", t("Compact view"), a.appearance.compactView, b.appearance.compactView, onOff);
  add("layout", t("Details pane"), before.details, draft.details, onOff);
  add("layout", t("Show categories"), a.appearance.showCategories, b.appearance.showCategories, onOff);
  add("layout", t("Sidebar sections"), a.appearance.hiddenSidebar ?? [], b.appearance.hiddenSidebar ?? [], hidden);
  add("layout", t("Toolbar buttons"), a.appearance.hiddenTools ?? [], b.appearance.hiddenTools ?? [], hidden);
  add("downloads", t("Default folder"), a.downloads.defaultDir, b.downloads.defaultDir);
  add("downloads", t("Sort into category folders"), a.downloads.useCategoryFolders, b.downloads.useCategoryFolders, onOff);
  add("downloads", t("When the file already exists"), a.downloads.conflict, b.downloads.conflict, (v: string) => (v === "ask" ? t("Ask me") : v === "rename" ? t("Rename the new file") : t("Overwrite")));
  add("downloads", t("Connections per download"), a.downloads.defaultConnections, b.downloads.defaultConnections);
  add("downloads", t("Downloads at once"), a.downloads.maxSimultaneous, b.downloads.maxSimultaneous, (v: number) => (v ? String(v) : t("No limit")));
  add("downloads", t("Start downloads automatically"), a.downloads.autoStart, b.downloads.autoStart, onOff);
  add("downloads", t("Continue downloads when Prism starts"), !!a.downloads.continueOnStart, !!b.downloads.continueOnStart, onOff);
  add("downloads", t("Extract archives when they finish"), a.archives?.autoExtract ?? false, b.archives?.autoExtract ?? false, onOff);
  add("downloads", t("Open finished files"), !!a.downloads.openWhenFinished, !!b.downloads.openWhenFinished, onOff);
  add("windows", t("Show the Download File dialog"), a.general.showCaptureDialog, b.general.showCaptureDialog, onOff);
  add("windows", t("Skip it for files with a category"), a.general.skipDialogForCategorized, b.general.skipDialogForCategorized, onOff);
  add("windows", t("Open a progress window for new downloads"), a.general.showProgressWindow, b.general.showProgressWindow, onOff);
  add("windows", t("Show the completion dialog"), a.general.showCompletionDialog, b.general.showCompletionDialog, onOff);
  add("windows", t("Play a sound when a download finishes"), a.sounds.enabled && a.sounds.onComplete, b.sounds.enabled && b.sounds.onComplete, onOff);
  add("windows", t("Launch at startup"), a.general.launchAtStartup, b.general.launchAtStartup, onOff);
  add("windows", IS_MAC ? t("Close button keeps Prism in the menu bar") : t("Close button hides to the tray"), a.general.closeToTray, b.general.closeToTray, onOff);
  add("windows", t("Watch the clipboard for links"), a.clipboard.monitor, b.clipboard.monitor, onOff);
  add("windows", t("Show announcements"), a.announcements?.enabled ?? true, b.announcements?.enabled ?? true, onOff);
  return lines;
}

function Review({ before, draft, onEdit }: { before: Draft; draft: Draft; onEdit: (step: number) => void }) {
  const lines = describe(before, draft);
  return (
    <>
      <Head title={lines.length ? t("Ready to save") : t("Nothing changed yet")} text={lines.length ? t("Save keeps these changes. Cancel leaves your settings as they were.") : t("Go back to any step to change something, or close the guide.")} />
      {lines.length > 0 && (
        <div className="greview" role="list">
          {lines.map((l) => (
            <div key={l.label} role="listitem" className="greview__row">
              <span className="greview__label">{l.label}</span>
              <span className="greview__from ellipsis" title={l.from}>
                {l.from}
              </span>
              <Icon name="arrow-right" size={13} className="greview__arrow flip-rtl" />
              <b className="greview__to ellipsis" title={l.to}>
                {l.to}
              </b>
              <button type="button" className="btn btn--ghost btn--sm" onClick={() => onEdit(l.step)}>
                {t("Change")}
              </button>
            </div>
          ))}
        </div>
      )}
      <p className="guide__note t-small text-tertiary">
        <Icon name="settings" size={13} /> {t("Everything else is in Settings, and you can run this guide again from Settings › General.")}
      </p>
    </>
  );
}
