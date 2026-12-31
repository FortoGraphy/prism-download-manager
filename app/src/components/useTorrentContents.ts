import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import { isAsleep, onAsleepChange } from "../lib/asleep";
import type { TorrentContents } from "../lib/types";

/** A torrent's files and pieces, read again every `intervalMs` while mounted and by the returned
 *  function. Not while the window is minimized or hidden (#396). */
export function useTorrentContents(id: string, intervalMs: number): [TorrentContents | null, () => Promise<void>] {
  const [contents, setContents] = useState<{ id: string; value: TorrentContents } | null>(null);
  const latest = useRef(0);
  const read = useCallback(async () => {
    const turn = ++latest.current;
    try {
      const value = await api.torrentContents(id);
      // An answer asked for earlier can come later: only the last one counts.
      if (turn === latest.current) setContents({ id, value });
    } catch {
      /* transient: keep the last snapshot */
    }
  }, [id]);
  useEffect(() => {
    const tick = () => {
      if (!isAsleep()) void read();
    };
    tick();
    const timer = window.setInterval(tick, intervalMs);
    const off = onAsleepChange(tick);
    return () => {
      latest.current++;
      off();
      window.clearInterval(timer);
    };
  }, [read, intervalMs]);
  return [contents?.id === id ? contents.value : null, read];
}
