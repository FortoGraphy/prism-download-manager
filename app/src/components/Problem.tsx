import { Component, type ErrorInfo, type ReactNode, useEffect } from "react";
import { api } from "../lib/api";
import { t } from "../lib/i18n";
import { describeProblem, reportProblem } from "../lib/problems";
import { parseRoute } from "../lib/route";
import { win } from "../lib/win";

/** Instead of an empty window (#566): what happened, and a way on. Plain elements only, so that
 *  it can be drawn whatever failed. */
export function Problem({ title, text, error }: { title: string; text: string; error?: unknown }) {
  useEffect(() => {
    const show = () => void win.show();
    // A main window that started in the background stays in the tray.
    if (parseRoute(location.hash).name === "main") api.mainWindowStartsVisible().then((visible) => visible !== false && show(), show);
    else show();
  }, []);
  return (
    <div className="problem" role="alert" data-tauri-drag-region>
      <h1>{title}</h1>
      <p>{text}</p>
      {error !== undefined && <pre className="problem__error selectable">{describeProblem(error).split("\n")[0]!.slice(0, 300)}</pre>}
      <div className="problem__buttons">
        <button type="button" className="btn btn--primary" onClick={() => location.reload()}>
          {t("Load it again")}
        </button>
        <button type="button" className="btn" onClick={() => void win.close()}>
          {t("Close")}
        </button>
      </div>
    </div>
  );
}

/** Catches what a view throws while it renders. React takes the whole page away otherwise. */
export class ProblemBoundary extends Component<{ children: ReactNode; quiet?: boolean }, { failed: boolean; error: unknown }> {
  state = { failed: false, error: undefined as unknown };

  static getDerivedStateFromError(error: unknown) {
    return { failed: true, error };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    reportProblem("the window could not be drawn", error);
    const where = info.componentStack?.trim().split("\n").slice(0, 4).join(" ");
    if (where) reportProblem(`in ${where}`);
  }

  render() {
    if (!this.state.failed) return this.props.children;
    if (this.props.quiet) return null;
    return <Problem title={t("Something went wrong")} text={t("Prism couldn't show this window. Your downloads keep running.")} error={this.state.error} />;
  }
}
