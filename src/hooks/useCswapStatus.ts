import { useEffect, useState } from "react";
import { api, type CswapStatus } from "@/lib/api";

/** How often cswap is asked; cswap paces its own usage requests underneath. */
const POLL_MS = 60_000;

type Snapshot = { status: CswapStatus | null; error: string | null; loading: boolean };

let snapshot: Snapshot = { status: null, error: null, loading: false };
const listeners = new Set<(s: Snapshot) => void>();
let timer: number | null = null;

function publish(next: Partial<Snapshot>) {
  snapshot = { ...snapshot, ...next };
  listeners.forEach((listener) => listener(snapshot));
}

/** Asks cswap again now. Every component using the hook gets the result. */
export async function refreshCswapStatus(): Promise<void> {
  publish({ loading: true });
  try {
    publish({ status: await api.getCswapStatus(), error: null, loading: false });
  } catch (e) {
    publish({ error: String(e), loading: false });
  }
}

/**
 * claude-swap account usage, shared by the sidebar and the status bar so
 * cswap is asked once per minute however many places show it.
 */
export function useCswapStatus(): Snapshot & { refresh: () => Promise<void> } {
  const [state, setState] = useState<Snapshot>(snapshot);

  useEffect(() => {
    listeners.add(setState);
    if (timer === null) {
      refreshCswapStatus();
      timer = window.setInterval(refreshCswapStatus, POLL_MS);
    }
    return () => {
      listeners.delete(setState);
      if (listeners.size === 0 && timer !== null) {
        window.clearInterval(timer);
        timer = null;
      }
    };
  }, []);

  return { ...state, refresh: refreshCswapStatus };
}
