import { useEffect } from "react";
import { BrandTile } from "../../components/LogoMark";
import { Icon, type IconName } from "../../design/icons";
import { patchSettings } from "../../lib/actions";
import { api } from "../../lib/api";
import { getLanguage, t, tk } from "../../lib/i18n";
import { openUrl, REPO_URL } from "../../lib/links";
import { openSend, openTools } from "../../lib/tools";
import { useApp } from "../../lib/store";
import { useUi } from "../../lib/ui";
import { versionNewer } from "../../lib/version";
import { BrowserConnect, useExtensionStatus } from "../BrowserConnect";

type Change = {
  since: string;
  icon: IconName;
  title: string;
  body: string;
  credit?: string;
  action?: "sounds" | "language" | "appearance" | "model" | "tools" | "statistics" | "automation" | "send" | "guide" | "downloads";
  /** Shown only in this UI language. */
  lang?: string;
};

/**
 * What this version brings (shown once after an update, and from About Prism), then what the
 * version before brought, for people updating from older ones. Titles and bodies are translated
 * where they're shown; `since` is the version that brought it; `credit` is the contributor's handle.
 */
const CHANGES: Change[] = [
  {
    since: "1.4.1",
    icon: "bolt",
    title: tk("Faster from slow-starting servers"),
    body: tk("Downloads from Real-Debrid and similar hosts speed up as they go, instead of staying slow."),
    credit: "moey88",
  },
  {
    since: "1.4.1",
    icon: "maximize",
    title: tk("Windows that stand out"),
    body: tk("They have an edge and a shadow, and they grow with Windows' own text size, so nothing is cut off."),
  },
  {
    since: "1.4.1",
    icon: "check",
    title: tk("Nothing lost when Prism closes"),
    body: tk("Running downloads are saved also when you log out, shut down or the system closes Prism."),
  },
  {
    since: "1.4.1",
    icon: "star",
    title: tk("Prism on Discord"),
    body: tk("Questions, ideas and news. The link is below About Prism in Settings."),
  },
  // 1.4.0
  {
    since: "1.4.0",
    icon: "send",
    title: tk("Prism Send (beta)"),
    body: tk("Send files, folders and text to phones and computers on the same Wi-Fi, straight from your downloads. Send faster with Prism."),
    action: "send",
  },
  {
    since: "1.4.0",
    icon: "settings",
    title: tk("Setup guide"),
    body: tk("Settings › General walks you through the look, the layout, downloads and windows, and saves it all at the end."),
    action: "guide",
  },
  {
    since: "1.4.0",
    icon: "file-archive",
    title: tk("Archives unpack themselves"),
    body: tk("ZIP, 7z, RAR and tar files can be extracted when they finish, with your saved passwords."),
    action: "downloads",
  },
  {
    since: "1.4.0",
    icon: "open-file",
    title: tk("Open files when they finish"),
    body: tk("Tick it in the download window, or turn it on for types like PDF in Settings › Downloads."),
  },
  {
    since: "1.4.0",
    icon: "bolt",
    title: tk("Lightweight mode"),
    body: tk("For older graphics cards and slow PCs: no glass, shadows or animations. Download windows also draw less while they download."),
    action: "appearance",
  },
  {
    since: "1.4.0",
    icon: "puzzle",
    title: tk("Browser extension 1.4.0"),
    body: tk("Magnet links, hold a key to send a download to Prism, a video button you can move, Kick and Douyin, and no double downloads in Firefox."),
    credit: "limburatorul, EbiDevSharp, JlassiRafet, tousifnehal",
  },
  {
    since: "1.4.0",
    icon: "move",
    title: tk("Drag to move"),
    body: tk("A finished file dragged into a folder can be moved as well as copied, and Prism follows it."),
  },
  {
    since: "1.4.0",
    icon: "stats",
    title: tk("Leave sites out of the statistics"),
    body: tk("Statistics can skip the sites you list."),
    credit: "abid112",
    action: "statistics",
  },
  {
    since: "1.4.0",
    icon: "bell",
    title: tk("Announcements"),
    body: tk("Now and then, news from Prism's authors, like a new community. Settings › General turns them off."),
  },
  {
    since: "1.4.0",
    icon: "globe",
    title: tk("Armenian"),
    body: tk("Prism speaks Armenian."),
    action: "language",
  },
];

/** An update from `seen` brings something listed here (a release of fixes alone opens nothing). */
export function bringsNews(seen: string): boolean {
  return shown().some((c) => versionNewer(c.since, seen));
}

/** The changes for the UI language (some concern only one). */
function shown(): Change[] {
  return CHANGES.filter((c) => !c.lang || c.lang === getLanguage());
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
          <p className="text-secondary">{t("Faster downloads from slow-starting servers, windows that stand out and a way to our Discord.")}</p>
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

      <ChangeList changes={shown()} />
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
              {c.action === "send" && (
                <button type="button" className="linkbtn" onClick={() => openSend()}>
                  {t("Try it")}
                </button>
              )}
              {c.action === "guide" && (
                <button type="button" className="linkbtn" onClick={() => openSheet({ kind: "guide" })}>
                  {t("Start the guide")}
                </button>
              )}
              {c.action === "downloads" && (
                <button type="button" className="linkbtn" onClick={() => openSheet({ kind: "settings", section: "downloads" })}>
                  {t("Turn it on")}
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
