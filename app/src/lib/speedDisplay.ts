import { formatSpeed } from "./format";
import { useApp } from "./store";

const bytes = (bps?: number | null, showZero = false) => formatSpeed(bps, false, showZero);
const megabits = (bps?: number | null, showZero = false) => formatSpeed(bps, true, showZero);

/** Subscribe to the unit preference even in memoized rows and secondary windows. */
export function useSpeedFormatter() {
  return useApp((s) => s.settings?.appearance.speedInMegabits ? megabits : bytes);
}
