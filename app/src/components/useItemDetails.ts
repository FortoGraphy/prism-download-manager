import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { isAsleep, onAsleepChange } from "../lib/asleep";
import type { ItemDetails } from "../lib/types";

/** Poll `api.itemDetails(id)` while mounted (and while `enabled`). Not while the window is
 *  minimized or hidden (#396): the next poll waits for it to be back. */
export function useItemDetails(id: string | null | undefined, intervalMs = 500, enabled = true): ItemDetails | null {
  const [details, setDetails] = useState<ItemDetails | null>(null);
  useEffect(() => {
    setDetails(null);
    if (!id || !enabled) return;
    let alive = true;
    let timer: number | undefined;
    let waiting = false;
    const tick = async () => {
      if (isAsleep()) {
        waiting = true;
        return;
      }
      try {
        const d = await api.itemDetails(id);
        if (alive) setDetails(d);
      } catch {
        /* transient: keep the last snapshot */
      }
      if (alive) timer = window.setTimeout(tick, intervalMs);
    };
    const off = onAsleepChange(() => {
      if (alive && waiting && !isAsleep()) {
        waiting = false;
        void tick();
      }
    });
    void tick();
    return () => {
      alive = false;
      off();
      window.clearTimeout(timer);
    };
  }, [id, intervalMs, enabled]);
  return details;
}
