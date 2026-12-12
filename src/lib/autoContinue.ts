/**
 * Auto-continue: a chat whose turn stopped on a usage limit is sent
 * "continue" once it can run again, either at once on another cswap account
 * or when the limit resets.
 *
 * What Claude Code 2.1.337 reports, read from its stream-json output and its
 * bundled schema: every request is followed by a `rate_limit_event` whose
 * `rate_limit_info` has `status` ("allowed" | "allowed_warning" | "rejected"),
 * `resetsAt` (Unix seconds) and per-window `unifiedWindows.{five_hour,
 * seven_day}.{status, resetsAt}`. A turn refused for usage ends in a `result`
 * with `is_error`, HTTP 429 in `api_error_status` or a limit message in
 * `result` (the same test as `telegram::is_usage_limit` in the backend).
 */

import type { CswapAccount } from "@/lib/api";

/** The prompt opcode sends to pick the work up again. */
export const CONTINUE_PROMPT = "continue";
/** Wait this long past a reset before sending, so the reset has happened. */
export const RESET_MARGIN_MS = 60_000;
/** With no reset time known anywhere, try again after this long. */
export const UNKNOWN_RESET_RETRY_MS = 30 * 60_000;
/** At most this many immediate continues on another account in a row. */
export const MAX_IMMEDIATE = 2;

/** How a turn that hit a usage limit ended. */
export interface LimitStop {
  /** When Claude Code says the limit resets (ms), if it said. */
  resetsAt: number | null;
  /** The prompt came from Telegram; opcode's bridge retries those itself. */
  telegram: boolean;
  /**
   * The account's sign-in expired rather than its usage: another cswap
   * account can take over at once, but there is no reset to wait for.
   */
  loginExpired?: boolean;
  /**
   * A Codex chat. Its limits belong to the ChatGPT account Codex signs in
   * with, so switching Claude accounts with cswap can't free it: it waits
   * for the reset Codex names.
   */
  codex: boolean;
}

/** Whether the chat runs on Codex: its `init` says so (see codex.rs). */
export function isCodexChat(messages: any[]): boolean {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m?.type === "system" && m.subtype === "init") return m.agent === "codex";
  }
  return false;
}

const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/**
 * The reset time in a Codex usage-limit message, in ms (local time, as
 * Codex writes it): "Try again at 3:45 PM." for today, or "try again at
 * Dec 13th, 2026 3:45 PM." (codex-rs/protocol/src/error.rs,
 * `format_retry_timestamp`). Null when the message names none.
 */
export function codexResetAt(text: string, now: number): number | null {
  const m = /try again at (?:([A-Za-z]{3}) (\d{1,2})(?:st|nd|rd|th)?, (\d{4}) )?(\d{1,2}):(\d{2}) ?([AP]M)/i.exec(text);
  if (!m) return null;
  let hour = Number(m[4]) % 12;
  if (m[6].toUpperCase() === "PM") hour += 12;
  const d = new Date(now);
  if (m[1]) {
    const month = MONTHS.indexOf(m[1].toLowerCase());
    if (month < 0) return null;
    d.setFullYear(Number(m[3]), month, Number(m[2]));
  }
  d.setHours(hour, Number(m[5]), 0, 0);
  return d.getTime();
}

function blocks(message: any): any[] {
  const content = message?.message?.content;
  return Array.isArray(content) ? content : [];
}

function promptText(message: any): string | null {
  if (message?.type !== "user" || message.isMeta || message.isSynthetic) return null;
  const content = message.message?.content;
  if (typeof content === "string") return content;
  const text = blocks(message).find((b) => b?.type === "text");
  return text ? String(text.text ?? "") : null;
}

/** A `result` that reports a used-up account. */
export function isUsageLimitResult(msg: any): boolean {
  if (msg?.type !== "result") return false;
  if (msg.is_error !== true && msg.subtype === "success") return false;
  if (msg.api_error_status === 429) return true;
  const text = String(msg.result ?? "").toLowerCase();
  return ["usage limit", "rate limit", "hit your limit", "limit reached", "out of usage"].some((p) => text.includes(p));
}

/**
 * A `result` that reports an account whose sign-in stopped working: HTTP 401,
 * or Claude Code's wording for it ("Failed to authenticate. API Error: 401
 * OAuth token has expired...", Claude Code 2.1.346). The same test as
 * `telegram::is_login_expired` in the backend.
 */
export function isLoginExpiredResult(msg: any): boolean {
  if (msg?.type !== "result") return false;
  if (msg.is_error !== true && msg.subtype === "success") return false;
  if (msg.api_error_status === 401) return true;
  const text = String(msg.result ?? "").toLowerCase();
  return ["failed to authenticate", "oauth token has expired", "please run /login", "invalid api key"].some((p) => text.includes(p));
}

/** The reset time a refused request reported, in ms. */
function rejectedReset(msg: any): number | null {
  const info = msg?.rate_limit_info;
  if (!info) return null;
  const times: number[] = [];
  if (info.status === "rejected" && Number.isFinite(info.resetsAt)) times.push(info.resetsAt);
  for (const w of Object.values(info.unifiedWindows ?? {}) as any[]) {
    if (w?.status === "rejected" && Number.isFinite(w.resetsAt)) times.push(w.resetsAt);
  }
  // Every rejected window must have reset before a request goes through.
  return times.length ? Math.max(...times) * 1000 : null;
}

/**
 * The usage-limit stop the chat's latest turn ended in, or null when the
 * latest turn did not end that way (or has not ended).
 */
export function usageLimitStop(messages: any[]): LimitStop | null {
  let start = messages.length;
  while (start > 0 && promptText(messages[start - 1]) === null) start--;
  const turn = messages.slice(start);
  let result: any = null;
  for (let i = turn.length - 1; i >= 0; i--) {
    if (turn[i]?.type === "result") {
      result = turn[i];
      break;
    }
  }
  if (!result) return null;
  const loginExpired = !isUsageLimitResult(result) && isLoginExpiredResult(result);
  if (!loginExpired && !isUsageLimitResult(result)) return null;

  let resetsAt: number | null = null;
  for (let i = turn.length - 1; i >= 0 && resetsAt === null; i--) {
    if (turn[i]?.type === "rate_limit_event") resetsAt = rejectedReset(turn[i]);
  }
  if (resetsAt === null) {
    // Older wording: "Claude AI usage limit reached|<unix seconds>"
    const m = /\|(\d{10})\b/.exec(String(result.result ?? ""));
    if (m) resetsAt = Number(m[1]) * 1000;
  }
  const codex = isCodexChat(messages);
  if (resetsAt === null && codex) resetsAt = codexResetAt(String(result.result ?? ""), Date.now());
  const prompt = start > 0 ? promptText(messages[start - 1]) ?? "" : "";
  const stop: LimitStop = { resetsAt, telegram: prompt.trimStart().startsWith("<telegram"), codex };
  if (loginExpired) stop.loginExpired = true;
  return stop;
}

/**
 * When the first cswap account is free again by its stored usage: the
 * latest reset among the windows it has used up. Accounts held out of
 * rotation, and windows already past their reset, are skipped. Null when no
 * account shows a used-up window with a future reset.
 */
export function accountsFreeAt(accounts: Array<CswapAccount & { disabled?: boolean }>, now: number): number | null {
  let best: number | null = null;
  for (const a of accounts) {
    if (a.disabled) continue;
    const resets: number[] = [];
    for (const w of [a.usage?.fiveHour, a.usage?.sevenDay]) {
      if (!w || w.pct == null || w.pct < 100 || !w.resetsAt) continue;
      const t = new Date(w.resetsAt).getTime();
      if (Number.isFinite(t) && t > now) resets.push(t);
    }
    if (resets.length === 0) continue;
    const free = Math.max(...resets);
    if (best === null || free < best) best = free;
  }
  return best;
}

/**
 * When to send "continue" after a stop no other account could take: the
 * earlier of Claude Code's reset and the first cswap account's reset, plus
 * RESET_MARGIN_MS. Times already past count as unknown, since running now
 * has just failed.
 */
export function continueAt(stopResetsAt: number | null, accountsFree: number | null, now: number): number {
  const known = [stopResetsAt, accountsFree].filter((t): t is number => t !== null && t > now);
  if (known.length === 0) return now + UNKNOWN_RESET_RETRY_MS;
  return Math.min(...known) + RESET_MARGIN_MS;
}

/** "3:05 PM", or "Tue 3:05 PM" when not today. */
export function formatContinueTime(at: number, now: number): string {
  const d = new Date(at);
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return d.toDateString() === new Date(now).toDateString()
    ? time
    : `${d.toLocaleDateString([], { weekday: "short" })} ${time}`;
}

/** "in 1h 12m", "in 4m", "in under a minute" */
export function formatWait(ms: number): string {
  const m = Math.ceil(ms / 60_000);
  if (m <= 1) return "in under a minute";
  if (m < 60) return `in ${m}m`;
  const h = Math.floor(m / 60);
  if (h < 48) return `in ${h}h ${String(m % 60).padStart(2, "0")}m`;
  return `in ${Math.round(h / 24)} days`;
}
