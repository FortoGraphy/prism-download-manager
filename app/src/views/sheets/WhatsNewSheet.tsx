import { useEffect } from "react";
import { BrandTile } from "../../components/LogoMark";
import { Icon, type IconName } from "../../design/icons";
import { patchSettings } from "../../lib/actions";
import { api } from "../../lib/api";
import { t, tk } from "../../lib/i18n";
import { openUrl, REPO_URL } from "../../lib/links";
import { openTools } from "../../lib/tools";
import { useApp } from "../../lib/store";
import { useUi } from "../../lib/ui";
import { versionNewer } from "../../lib/version";
import { BrowserConnect, useExtensionStatus } from "../BrowserConnect";

type Change = { since: string; icon: IconName; title: string; body: string; credit?: string; action?: "sounds" | "language" | "appearance" | "model" | "tools" | "statistics" | "automation" };

/**
 * What this version brings (shown once after an update, and from About Prism), then what the
 * version before brought, for people updating from older ones. Titles and bodies are translated
 * where they're shown; `since` is the version that brought it; `credit` is the contributor's handle.
 */
const CHANGES: Change[] = [
  {
    since: "1.3.3",
    icon: "music",
    title: tk("Audio in more formats"),
    body: tk("Audio only in the video window saves MP3, M4A, Opus or FLAC."),
  },
  {
    since: "1.3.3",
    icon: "torrent",
    title: tk("Faster torrents"),
    body: tk("Peers can now connect to Prism too, and a torrent that stands still starts again by itself."),
    credit: "MrBlizo",
  },
  {
    since: "1.3.3",
    icon: "sidebar",
    title: tk("Sidebar sections"),
    body: tk("Queues, Tools and Grabber can be hidden from the sidebar."),
    credit: "Abosmra",
    action: "appearance",
  },
  {
    since: "1.3.3",
    icon: "monitor",
    title: tk("System title bar"),
    body: tk("Prism's windows can have the system's own title bar and frame."),
    credit: "limburatorul",
    action: "appearance",
  },
  {
    since: "1.3.3",
    icon: "lock",
    title: tk("Browser sign-in"),
    body: tk("Choose the sites whose browser sign-in Prism may use for downloads."),
    credit: "limburatorul",
  },
  {
    since: "1.3.3",
    icon: "globe",
    title: tk("Persian"),
    body: tk("Prism speaks Persian."),
    credit: "EbiDevSharp",
    action: "language",
  },
  // 1.3.2
  {
    since: "1.3.2",
    icon: "columns",
    title: tk("Arrange the columns"),
    body: tk("Drag a column header to put the column where you want it."),
    credit: "JlassiRafet",
  },
  {
    since: "1.3.2",
    icon: "sidebar",
    title: tk("Narrow sidebar"),
    body: tk("The button next to the Prism logo narrows the sidebar to its icons."),
    credit: "JlassiRafet",
  },
  {
    since: "1.3.2",
    icon: "tag",
    title: tk("Move to category"),
    body: tk("Right-click downloads to move them to another category."),
    credit: "limburatorul",
  },
  {
    since: "1.3.2",
    icon: "subtitle",
    title: tk("Auto-generated subtitles"),
    body: tk("When a video has no subtitles in your languages, Prism can save the ones the site made automatically."),
  },
  {
    since: "1.3.2",
    icon: "globe",
    title: tk("Greek"),
    body: tk("Prism speaks Greek."),
    credit: "Camthalion77",
    action: "language",
  },
];

/** An update from `seen` brings something listed here (a release of fixes alone opens nothing). */
export function bringsNews(seen: string): boolean {
  return CHANGES.some((c) => versionNewer(c.since, seen));
}

/** Where every version's changes are listed. */
const RELEASES_URL = `${REPO_URL}/releases`;

/**
 * "What's new" after an update: the browser extension from the Chrome Web Store first (one
 * click, updates itself; replaces one added by hand), then what else changed.
 */
export function WhatsNewSheet() {
  const version = useApp((s) => s.version);
  const { status, connected } = useExtensionStatus();
  const fromStore = connected && status?.extensionInstallType === "normal";
  return (
    <div className="whatsnew">
      <header className="whatsnew__head">
        <BrandTile size={52} />
        <div>
          <h2>{t("Prism {version} is here", { version })}</h2>
          <p className="text-secondary">{t("Audio in more formats, faster torrents, a system title bar and Persian.")}</p>
        </div>
      </header>

      <section className="whatsnew__store card">
        <div className="whatsnew__storehead">
          <Icon name="puzzle" size={18} className="text-accent" />
          <div>
            <b>{t("Add Prism to your browser in one click")}</b>
            <div className="t-small text-secondary">
              {t("From the Chrome Web Store, for Chrome, Edge, Brave, Opera, Vivaldi and Helium. It updates by itself, so there's nothing to reload after a Prism update.")}
            </div>
          </div>
        </div>
        {fromStore ? (
          <div className="bstatus bstatus--ok" role="status">
            <span className="bstatus__icon">
              <Icon name="check" size={16} strokeWidth={2.4} />
            </span>
            <div>
              <b>{t("You're all set.")}</b> {t("Your browser runs Prism from the Chrome Web Store.")}
            </div>
          </div>
        ) : (
          <BrowserConnect status={status} connected={connected} />
        )}
      </section>

      <ChangeList changes={CHANGES} />
      <p className="whatsnew__older t-small text-secondary">
        {t("Every change, version by version:")}{" "}
        <button type="button" className="linkbtn" onClick={() => void openUrl(RELEASES_URL)}>
          {t("Release notes")}
        </button>
      </p>
      <p className="whatsnew__star t-small text-secondary">
        <Icon name="star" size={14} className="text-accent" />
        <span>
          {t("Enjoying Prism? A star on GitHub helps more people find it.")}{" "}
          <button type="button" className="linkbtn" onClick={() => void openUrl(REPO_URL)}>
            {t("Star on GitHub")}
          </button>
        </span>
      </p>
    </div>
  );
}

function ChangeList({ changes }: { changes: Change[] }) {
  const openSheet = useUi((s) => s.openSheet);
  return (
    <ul className="whatsnew__list">
      {changes.map((c) => (
        <li key={c.title}>
          <span className="whatsnew__icon">
            <Icon name={c.icon} size={16} />
          </span>
          <div>
            <b>{t(c.title)}</b>
            <div className="t-small text-secondary">
              {t(c.body)}
              {c.credit && ` ${t("Thanks to {name}!", { name: c.credit })}`}{" "}
              {c.action === "sounds" && (
                <button type="button" className="linkbtn" onClick={() => openSheet({ kind: "settings", section: "sounds" })}>
                  {t("Try them")}
                </button>
              )}
              {c.action === "appearance" && (
                <button type="button" className="linkbtn" onClick={() => openSheet({ kind: "settings", section: "appearance" })}>
                  {t("Try it")}
                </button>
              )}
              {c.action === "automation" && (
                <button type="button" className="linkbtn" onClick={() => openSheet({ kind: "settings", section: "automation" })}>
                  {t("Set it up")}
                </button>
              )}
              {c.action === "statistics" && (
                <button type="button" className="linkbtn" onClick={() => openSheet({ kind: "settings", section: "statistics" })}>
                  {t("Take a look")}
                </button>
              )}
              {c.action === "model" && (
                <button type="button" className="linkbtn" onClick={() => void api.openWindow("model")}>
                  {t("Try it")}
                </button>
              )}
              {c.action === "tools" && (
                <button type="button" className="linkbtn" onClick={() => openTools({ tab: "convert", paths: [] })}>
                  {t("Try it")}
                </button>
              )}
              {c.action === "language" && (
                <button type="button" className="linkbtn" onClick={() => openSheet({ kind: "settings", section: "general" })}>
                  {t("Choose a language")}
                </button>
              )}
            </div>
          </div>
        </li>
      ))}
    </ul>
  );
}

/**
 * Opens "What's new" once after Prism was updated, when the main window is on screen (not while
 * it starts hidden in the tray). A fresh install shows the onboarding instead and only records
 * the version.
 */
export function useWhatsNew() {
  const version = useApp((s) => s.version);
  const seen = useApp((s) => s.settings?.lastSeenVersion);
  const onboarded = useApp((s) => s.settings?.onboardingDone);
  useEffect(() => {
    if (!version || seen === undefined || onboarded === undefined || seen === version) return;
    if (!onboarded || (seen && (!versionNewer(version, seen) || !bringsNews(seen)))) {
      void patchSettings({ lastSeenVersion: version });
      return;
    }
    const show = () => {
      if (document.visibilityState !== "visible") return false;
      if (!useUi.getState().sheet) useUi.getState().openSheet({ kind: "whatsnew" });
      void patchSettings({ lastSeenVersion: version });
      return true;
    };
    if (show()) return;
    const onVisible = () => {
      if (show()) document.removeEventListener("visibilitychange", onVisible);
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  }, [version, seen, onboarded]);
}
