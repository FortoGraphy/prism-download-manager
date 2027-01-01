import { Icon } from "../design/icons";
import { api, type IntegrationStatus } from "../lib/api";
import { t } from "../lib/i18n";
import { IS_MAC } from "../lib/platform";
import { toast } from "../lib/ui";

type SafariState = NonNullable<IntegrationStatus["safari"]> | "unavailable";

// SafariServices reports whether this app's extension is enabled. A recent
// message from Chrome or Firefox says nothing about Safari's setting.
export function safariState(status: IntegrationStatus | null): SafariState | null {
  if (!IS_MAC || status?.safari == null) return null;
  return status.hostExists === false ? "unavailable" : status.safari;
}

function safariSummary(state: SafariState) {
  switch (state) {
    case "enabled": return t("Prism for Safari is enabled");
    case "disabled": return t("Turn on Prism for Safari");
    case "unknown": return t("Check the extension in Safari");
    case "unavailable": return t("Reinstall Prism to restore its browser helper.");
  }
}

export async function openSafariSettings() {
  try {
    await api.openSafariSettings();
  } catch {
    toast(t("Couldn't open Safari settings"), { kind: "error", body: t("Safari → Settings → Extensions"), ms: 6000 });
  }
}

export function SafariRow({ state }: { state: SafariState }) {
  const ready = state === "enabled";
  const label = ready ? t("Ready") : state === "disabled" ? t("Off") : state === "unavailable" ? t("Missing") : t("Unknown");
  return (
    <div className="srow">
      <Icon name="browser" size={18} />
      <div className="srow__txt">
        <div className="srow__t1">Safari</div>
        <div className="srow__t2">{safariSummary(state)}</div>
      </div>
      {state !== "unavailable" && (
        <button type="button" className="btn btn--sm" onClick={openSafariSettings}>{t("Safari Settings")}</button>
      )}
      <span className={`badge ${ready ? "badge--success" : "badge--warning"}`}>
        <Icon name={ready ? "status-completed" : "warning"} size={12} strokeWidth={2} />
        {label}
      </span>
    </div>
  );
}

export function SafariGuide({ state }: { state: SafariState }) {
  if (state === "unavailable") return <div className="banner banner--warn">{safariSummary(state)}</div>;
  return (
    <ol className="bsteps">
      <li className="bstep">
        <span className="bstep__n">1</span>
        <div className="bstep__txt">
          <div className="bstep__t" role="status">{safariSummary(state)}</div>
          <div className="bstep__d">{t("Safari → Settings → Extensions")}</div>
        </div>
        <button type="button" className="btn btn--primary" onClick={openSafariSettings}>
          <Icon name="settings" size={15} /> {t("Safari Settings")}
        </button>
      </li>
      <li className="bstep">
        <span className="bstep__n">2</span>
        <div className="bstep__txt">
          <div className="bstep__t">{t("Download with Prism")}</div>
          <div className="bstep__d">{t("Right-click a direct file link and choose “{button}”.", { button: "Download with Prism" })}</div>
        </div>
      </li>
      <li className="bstep">
        <span className="bstep__n">3</span>
        <div className="bstep__txt">
          <div className="bstep__t">{t("Browser capture")}</div>
          <div className="bstep__d">{t("For automatic downloads, allow website access, turn on “{toggle}” in the Prism toolbar menu and reload the page.", { toggle: "Capture file links" })}</div>
        </div>
      </li>
    </ol>
  );
}
