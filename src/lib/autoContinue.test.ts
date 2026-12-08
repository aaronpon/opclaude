import { describe, expect, test } from "bun:test";
import {
  RESET_MARGIN_MS,
  UNKNOWN_RESET_RETRY_MS,
  accountsFreeAt,
  continueAt,
  formatWait,
  isUsageLimitResult,
  usageLimitStop,
} from "./autoContinue";

const prompt = (text: string) => ({ type: "user", message: { role: "user", content: [{ type: "text", text }] } });
const toolResult = { type: "user", message: { content: [{ type: "tool_result", tool_use_id: "t1", content: "ok" }] } };
const limited = { type: "result", subtype: "success", is_error: true, result: "You've hit your limit · resets 3pm" };
const ok = { type: "result", subtype: "success", is_error: false, result: "Done" };
// The shape Claude Code 2.1.337 sends, with status "rejected" on the used-up window
const rejected = (resetsAt: number) => ({
  type: "rate_limit_event",
  rate_limit_info: {
    status: "rejected",
    resetsAt,
    rateLimitType: "five_hour",
    unifiedWindows: {
      five_hour: { utilization: 1, resetsAt, status: "rejected" },
      seven_day: { utilization: 0.4, resetsAt: resetsAt + 86_400, status: "allowed" },
    },
  },
});

describe("isUsageLimitResult", () => {
  test("recognises refused turns", () => {
    expect(isUsageLimitResult(limited)).toBe(true);
    expect(isUsageLimitResult({ type: "result", is_error: true, api_error_status: 429, result: "" })).toBe(true);
    expect(isUsageLimitResult({ type: "result", is_error: true, result: "Claude AI usage limit reached|1796748600" })).toBe(true);
  });

  test("leaves other results alone", () => {
    expect(isUsageLimitResult(ok)).toBe(false);
    expect(isUsageLimitResult({ type: "result", subtype: "success", is_error: false, result: "the rate limit is 5/s" })).toBe(false);
    expect(isUsageLimitResult({ type: "result", is_error: true, result: "API Error: 500" })).toBe(false);
  });
});

describe("usageLimitStop", () => {
  test("takes the reset from the rejected rate_limit_event", () => {
    const stop = usageLimitStop([prompt("build it"), rejected(1796748600), limited]);
    expect(stop).toEqual({ resetsAt: 1796748600 * 1000, telegram: false });
  });

  test("falls back to the reset in the result text", () => {
    const result = { type: "result", is_error: true, result: "Claude AI usage limit reached|1796748600" };
    expect(usageLimitStop([prompt("x"), result])?.resetsAt).toBe(1796748600 * 1000);
  });

  test("an unknown reset is null", () => {
    expect(usageLimitStop([prompt("x"), limited])?.resetsAt).toBeNull();
  });

  test("only the latest turn counts", () => {
    expect(usageLimitStop([prompt("a"), limited, prompt("b"), ok])).toBeNull();
    expect(usageLimitStop([prompt("a"), ok, prompt("b")])).toBeNull();
    // A tool result is not a new prompt
    expect(usageLimitStop([prompt("a"), toolResult, limited])).not.toBeNull();
  });

  test("marks Telegram prompts", () => {
    expect(usageLimitStop([prompt('<telegram user="me">hi</telegram>'), limited])?.telegram).toBe(true);
  });
});

describe("accountsFreeAt", () => {
  const now = Date.parse("2026-12-08T12:00:00Z");
  const account = (n: number, five: [number, string], seven: [number, string], extra = {}) => ({
    number: n,
    email: `a${n}@example.com`,
    active: n === 1,
    usage: { fiveHour: { pct: five[0], resetsAt: five[1] }, sevenDay: { pct: seven[0], resetsAt: seven[1] } },
    ...extra,
  });

  test("the first account to be free, after all its used-up windows reset", () => {
    const accounts = [
      account(1, [100, "2026-12-08T14:00:00Z"], [40, "2026-12-12T00:00:00Z"]),
      account(2, [100, "2026-12-08T13:00:00Z"], [100, "2026-12-10T00:00:00Z"]),
    ];
    expect(accountsFreeAt(accounts, now)).toBe(Date.parse("2026-12-08T14:00:00Z"));
  });

  test("skips disabled accounts and windows already reset", () => {
    const accounts = [
      account(1, [100, "2026-12-08T11:00:00Z"], [20, "2026-12-12T00:00:00Z"]),
      account(2, [100, "2026-12-08T12:30:00Z"], [20, "2026-12-12T00:00:00Z"], { disabled: true }),
    ];
    expect(accountsFreeAt(accounts, now)).toBeNull();
  });
});

describe("continueAt", () => {
  const now = 1_000_000;
  test("the earlier known reset, plus a margin", () => {
    expect(continueAt(now + 5_000, now + 9_000, now)).toBe(now + 5_000 + RESET_MARGIN_MS);
    expect(continueAt(null, now + 9_000, now)).toBe(now + 9_000 + RESET_MARGIN_MS);
  });

  test("past or unknown resets retry later", () => {
    expect(continueAt(now - 1, null, now)).toBe(now + UNKNOWN_RESET_RETRY_MS);
    expect(continueAt(null, null, now)).toBe(now + UNKNOWN_RESET_RETRY_MS);
  });
});

test("formatWait", () => {
  expect(formatWait(30_000)).toBe("in under a minute");
  expect(formatWait(4 * 60_000)).toBe("in 4m");
  expect(formatWait(72 * 60_000)).toBe("in 1h 12m");
  expect(formatWait(3 * 86_400_000)).toBe("in 3 days");
});
