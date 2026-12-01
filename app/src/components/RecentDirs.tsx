import { t } from "../lib/i18n";
import { useApp } from "../lib/store";
import { IconButton } from "./IconButton";
import { openMenuAt } from "./MenuHost";

/** The folders downloads went to lately (#212), next to a save folder's Browse… button. */
export function RecentDirs({ current, onPick }: { current: string; onPick: (dir: string) => void }) {
  const dirs = useApp((s) => s.settings?.downloads.recentDirs ?? []);
  if (!dirs.length) return null;
  return (
    <IconButton
      icon="history"
      variant="button"
      label={t("Recent folders")}
      onClick={(e) =>
        openMenuAt(e.currentTarget, [
          { heading: t("Recent folders") },
          ...dirs.map((d) => ({ label: d, checked: d === current.trim(), onSelect: () => onPick(d) })),
        ])
      }
    />
  );
}
