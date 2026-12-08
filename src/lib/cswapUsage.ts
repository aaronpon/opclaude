import type { CswapAccount, CswapStatus, CswapWindow } from "./api";

/**
 * cswap's default switch line when its settings set none (claude-swap
 * `settings.py`, `AutoSwitchSettings.threshold`).
 */
export const CSWAP_DEFAULT_THRESHOLD = 90;

/** Time left until an ISO timestamp, as "4h 12m" / "3d 2h" / "12m". */
export function timeLeft(iso: string | undefined, now: number = Date.now()): string | null {
  if (!iso) return null;
  const ms = new Date(iso).getTime() - now;
  if (!Number.isFinite(ms) || ms <= 0) return null;
  const minutes = Math.round(ms / 60_000);
  const days = Math.floor(minutes / 1440);
  const hours = Math.floor((minutes % 1440) / 60);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes % 60}m`;
  return `${minutes}m`;
}

export function shortEmail(email: string): string {
  return email.split("@")[0];
}

/**
 * The usage figure to show for a window, or null when there is none to
 * trust. cswap reports `pct: null` when the usage API gave no figure, and
 * once `resetsAt` has passed the figure describes the window that ended;
 * cswap's own views print `?` for both (claude-swap docs/json-output.md,
 * "Usage windows").
 */
export function shownPct(window: CswapWindow | undefined, now: number = Date.now()): number | null {
  const pct = window?.pct;
  if (typeof pct !== "number" || !Number.isFinite(pct)) return null;
  if (window?.resetsAt) {
    const reset = new Date(window.resetsAt).getTime();
    if (Number.isFinite(reset) && reset <= now) return null;
  }
  return pct;
}

/** A window's figure as "23%", or "?" when there is none to show. */
export function pctLabel(window: CswapWindow | undefined, now: number = Date.now()): string {
  const pct = shownPct(window, now);
  return pct === null ? "?" : `${Math.round(pct)}%`;
}

/** Bar colour: Claude orange normally, amber near the line, red at or over it. */
export function barColor(pct: number, line: number): string {
  if (pct >= line) return "bg-destructive";
  if (pct >= line - 15) return "bg-amber-500";
  return "bg-primary";
}

/** The `poll` event of `cswap auto --once --dry-run --json`, when it ran. */
export function pollEvent(status: CswapStatus | null | undefined): Record<string, any> | undefined {
  return status?.auto?.find((e) => e.event === "poll");
}

/**
 * Where cswap switches an account away, per window. The 5-hour line is the
 * account's own threshold (`cswap threshold N <pct>`) or the global one; the
 * 7-day line is `autoswitch.weeklyThreshold` when that is set, and the 5-hour
 * line otherwise (claude-swap `lines.py`, `window_line`). The poll event
 * carries the global `threshold`, and `weeklyThreshold` only when it is set.
 */
export function switchLines(
  account: Pick<CswapAccount, "threshold">,
  poll: Record<string, any> | undefined,
): { fiveHour: number; sevenDay: number } {
  const global = typeof poll?.threshold === "number" ? poll.threshold : CSWAP_DEFAULT_THRESHOLD;
  const fiveHour = typeof account.threshold === "number" ? account.threshold : global;
  const weekly = typeof poll?.weeklyThreshold === "number" ? poll.weeklyThreshold : null;
  return { fiveHour, sevenDay: weekly ?? fiveHour };
}

/** Plain-language line for what auto-switch would do now, from `cswap auto --once --dry-run --json`. */
export function autoSummary(status: CswapStatus, accounts: CswapAccount[]): string | null {
  const events = status.auto ?? [];
  const label = (ref?: { number?: number | string; email?: string }) => {
    if (!ref) return "?";
    const account = accounts.find((a) => String(a.number) === String(ref.number));
    return account ? shortEmail(account.email) : ref.email ? shortEmail(ref.email) : `#${ref.number}`;
  };
  const sw = events.find((e) => e.event === "switch");
  if (sw) return `Would switch now: ${label(sw.from)} → ${label(sw.to)}`;
  if (events.some((e) => e.event === "all-exhausted")) return "All accounts are at their limit";
  const no = events.find((e) => e.event === "no-switch");
  if (!no) return null;
  const reasons: Record<string, string> = {
    "below-threshold": "Next switch when usage passes the threshold",
    cooldown: "Just switched; waiting out the cooldown",
    "no-candidates": "No other account to switch to",
    "no-viable-target": "No other account has room left",
  };
  const text = reasons[no.reason] ?? `No switch (${no.reason})`;
  return no.detail ? `${text} · ${no.detail}` : text;
}
