import type { AutoSwitchStatus } from "./api";

/** Plain-language line for one `cswap auto --json` event. */
export function describeAutoEvent(event: Record<string, any>): string | null {
  const who = (ref?: { number?: number | string; email?: string }) =>
    ref ? (ref.email ? ref.email.split("@")[0] : `account ${ref.number}`) : "?";
  switch (event.event) {
    case "switch":
      return `Switched ${who(event.from)} → ${who(event.to)}`;
    case "all-exhausted":
      return "Every account is at its limit";
    case "account-quarantined":
      return "An account needs a new login (cswap add)";
    case "error":
      return `Error: ${event.message}`;
    default:
      return null;
  }
}

/** How a status reads in a few words. */
export function autoSwitchState(status: AutoSwitchStatus | null): string {
  if (!status) return "Checking…";
  if (status.running) return "Running";
  if (status.enabled && status.externalPids.length > 0) return "Running in another window";
  if (status.enabled) return "Starting…";
  return "Off";
}

/**
 * cswap's highest switch line: `autoswitch.threshold` and `weeklyThreshold`
 * accept at most 99.9 (claude-swap `settings.py`, `ACCOUNT_THRESHOLD_MAX`).
 */
export const CSWAP_MAX_LINE = 99.9;

/**
 * A switch line as cswap stores it. 100, "use the account until it is
 * full", becomes cswap's ceiling: it then switches once a reading reaches
 * 99.9%, and the readings seen so far are whole percentages.
 */
export function toCswapLine(pct: number): number {
  return pct > CSWAP_MAX_LINE ? CSWAP_MAX_LINE : pct;
}

/** A switch line as the settings show it: cswap's ceiling reads as 100. */
export function fromCswapLine(pct: number): number {
  return pct >= CSWAP_MAX_LINE ? 100 : pct;
}
