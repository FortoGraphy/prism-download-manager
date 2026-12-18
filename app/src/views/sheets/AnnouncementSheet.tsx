import { useEffect, useState } from "react";
import { Checkbox } from "../../components/Controls";
import { Modal } from "../../components/Modal";
import { Icon } from "../../design/icons";
import { patchSettings } from "../../lib/actions";
import { type Announcement, type Block, iconName, markSeen, nextAnnouncement, SAMPLE, safeColor, safeUrl, type Text, textOf } from "../../lib/announcements";
import { api, inTauri, onAppEvent } from "../../lib/api";
import { getLanguage, t } from "../../lib/i18n";
import { openUrl } from "../../lib/links";
import { IS_MAC, IS_WINDOWS } from "../../lib/platform";
import { useApp } from "../../lib/store";
import { attempt, useUi } from "../../lib/ui";

/** Shows a new announcement when one comes, if nothing else is open (else at the next chance). */
export function useAnnouncements() {
  const enabled = useApp((s) => s.settings?.announcements?.enabled ?? true);
  const onboarded = useApp((s) => s.settings?.onboardingDone);
  const seen = useApp((s) => s.settings?.announcements?.seen);
  const version = useApp((s) => s.version);
  const [feed, setFeed] = useState<unknown>(null);

  useEffect(() => {
    if (!inTauri) {
      // The browser preview: `?announce=demo` shows a sample.
      if (new URLSearchParams(location.search).get("announce") === "demo") setFeed({ announcements: [SAMPLE] });
      return;
    }
    let off: (() => void) | undefined;
    let gone = false;
    void api.announcementsFeed().then(
      (f) => !gone && f && setFeed(f),
      () => undefined,
    );
    void onAppEvent<unknown>("announcements", (f) => setFeed(f)).then((u) => (gone ? u() : (off = u)));
    return () => {
      gone = true;
      off?.();
    };
  }, []);

  useEffect(() => {
    if (!feed || !enabled || !onboarded || !version) return;
    const now = new Date();
    const today = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
    const next = nextAnnouncement(feed, { version, language: getLanguage(), platform: IS_MAC ? "macos" : IS_WINDOWS ? "windows" : "linux", today, seen: seen ?? [] });
    if (!next) return;
    const show = () => {
      const ui = useUi.getState();
      if (document.visibilityState !== "visible" || ui.sheet || ui.dialog) return false;
      ui.openSheet({ kind: "announcement", announcement: next });
      void patchSettings({ announcements: { seen: markSeen(seen ?? [], next.id) } });
      return true;
    };
    if (show()) return;
    // Something else is open (What's new, Settings…) or the window is hidden: as soon as that
    // changes. (Showing it marks it seen, which re-runs this and ends the waiting.)
    let done = false;
    const retry = () => {
      if (!done && show()) {
        done = true;
        stop();
      }
    };
    const unsubscribe = useUi.subscribe((ui, before) => {
      if ((before.sheet || before.dialog) && !ui.sheet && !ui.dialog) setTimeout(retry, 400);
    });
    document.addEventListener("visibilitychange", retry);
    const stop = () => {
      unsubscribe();
      document.removeEventListener("visibilitychange", retry);
    };
    return stop;
  }, [feed, enabled, onboarded, seen, version]);
}

function Glyph({ icon, size }: { icon?: string; size: number }) {
  const name = iconName(icon);
  if (name) return <Icon name={name} size={size} />;
  return icon ? <span className="announce__emoji" style={{ fontSize: size }}>{[...icon].slice(0, 2).join("")}</span> : <Icon name="message" size={size} />;
}

function BlockView({ block: raw, lang }: { block: Text | Block; lang: string }) {
  if (typeof raw === "string" || !("type" in raw)) return <p>{textOf(raw as Text, lang)}</p>;
  const block = raw as Block;
  switch (block.type) {
    case "text":
      return <p>{textOf(block.text, lang)}</p>;
    case "list":
      return (
        <ul>
          {(block.items ?? []).map((item, i) => (
            <li key={i}>{textOf(item, lang)}</li>
          ))}
        </ul>
      );
    case "note":
      return (
        <p className="announce__note">
          <Glyph icon={block.icon ?? "info"} size={14} />
          <span>{textOf(block.text, lang)}</span>
        </p>
      );
    case "image": {
      const src = safeUrl(block.src);
      return src ? <img className="announce__img" src={src} alt={textOf(block.alt, lang)} loading="lazy" referrerPolicy="no-referrer" /> : null;
    }
    default:
      return null;
  }
}

/** One announcement, like What's new: a picture or a badge, the text, link buttons. */
export function AnnouncementSheet({ announcement: a, onClose }: { announcement: Announcement; onClose: () => void }) {
  const lang = getLanguage();
  const [mute, setMute] = useState(false);
  const color = safeColor(a.color);
  const image = safeUrl(a.image);
  const close = () => {
    if (mute) void patchSettings({ announcements: { enabled: false } });
    onClose();
  };
  return (
    <Modal
      open
      onClose={close}
      width={540}
      title={t("Announcement")}
      icon={<Icon name="bell" size={17} className="text-accent" />}
      className="announce"
      footer={
        <>
          <Checkbox checked={mute} onChange={setMute}>
            {t("Don’t show announcements")}
          </Checkbox>
          <span className="spacer" />
          <button type="button" className="btn btn--primary" onClick={close} data-autofocus>
            {t("Close")}
          </button>
        </>
      }
    >
      <article className="announce__body" style={color ? { ["--announce" as string]: color } : undefined}>
        {image ? (
          <img className="announce__hero" src={image} alt={textOf(a.imageAlt, lang)} referrerPolicy="no-referrer" />
        ) : (
          <span className={`announce__badge${color ? " has-color" : ""}`} aria-hidden>
            <Glyph icon={a.icon} size={26} />
          </span>
        )}
        <h2>{textOf(a.title, lang)}</h2>
        {a.subtitle && <p className="announce__sub">{textOf(a.subtitle, lang)}</p>}
        <div className="announce__text">
          {(a.body ?? []).map((b, i) => (
            <BlockView key={i} block={b} lang={lang} />
          ))}
        </div>
        {!!a.buttons?.length && (
          <div className="announce__buttons">
            {a.buttons.map((b, i) => {
              const url = safeUrl(b.url);
              if (!url) return null;
              const own = safeColor(b.color);
              return (
                <button
                  key={i}
                  type="button"
                  className={`announce__btn${b.style === "primary" ? " is-primary" : ""}${own ? " has-color" : ""}`}
                  style={own ? { ["--btn" as string]: own } : undefined}
                  title={url}
                  onClick={() => void attempt(openUrl(url), t("Could not open the link"))}
                >
                  <Glyph icon={b.icon ?? "external"} size={16} />
                  <span>{textOf(b.label, lang)}</span>
                </button>
              );
            })}
          </div>
        )}
      </article>
    </Modal>
  );
}
