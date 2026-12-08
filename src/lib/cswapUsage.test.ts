import { describe, expect, test } from "bun:test";
import type { CswapAccount, CswapStatus } from "./api";
import {
  CSWAP_DEFAULT_THRESHOLD,
  autoSummary,
  barColor,
  pctLabel,
  pollEvent,
  shownPct,
  switchLines,
  timeLeft,
} from "./cswapUsage";

const NOW = Date.parse("2026-12-07T10:50:00Z");
const LATER = "2026-12-07T15:39:59Z";
const EARLIER = "2026-12-07T09:00:00Z";

/** Rows in the shape `cswap list --json` prints (cswap 1.3.0b1), with made-up accounts. */
const accounts: CswapAccount[] = [
  {
    number: 2,
    email: "alpha@example.com",
    active: true,
    usageStatus: "ok",
    usage: { fiveHour: { pct: 2.0, resetsAt: LATER }, sevenDay: { pct: 23.0, resetsAt: "2026-12-11T22:59:59Z" } },
    plan: { label: "Pro" },
  },
  {
    number: 3,
    email: "beta@example.com",
    active: false,
    usageStatus: "ok",
    usage: { fiveHour: { pct: 78.0, resetsAt: LATER }, sevenDay: { pct: 84.0, resetsAt: "2026-12-08T17:59:59Z" } },
    threshold: 85,
  },
];

/** The two lines `cswap auto --once --dry-run --json` printed with a weekly line set. */
const pollWithWeekly = {
  schemaVersion: 1,
  event: "poll",
  ts: "2026-12-07T10:50:00Z",
  active: { number: 2, email: "alpha@example.com" },
  headroomPct: { "2": 77, "3": 16 },
  threshold: 97.0,
  weeklyThreshold: 50.0,
  windowsPct: { "2": { "5h": 2, "7d": 23 }, "3": { "5h": 78, "7d": 84 } },
};
const belowThreshold = { schemaVersion: 1, event: "no-switch", ts: "2026-12-07T10:50:00Z", reason: "below-threshold", detail: "" };

describe("switchLines", () => {
  test("the 7-day window uses the weekly line when one is set", () => {
    expect(switchLines({}, pollWithWeekly)).toEqual({ fiveHour: 97, sevenDay: 50 });
  });

  test("without a weekly line both windows use the 5-hour line", () => {
    const { weeklyThreshold: _unset, ...poll } = pollWithWeekly;
    expect(switchLines({}, poll)).toEqual({ fiveHour: 97, sevenDay: 97 });
  });

  test("an account's own threshold replaces the global 5-hour line", () => {
    expect(switchLines({ threshold: 85 }, pollWithWeekly)).toEqual({ fiveHour: 85, sevenDay: 50 });
    const { weeklyThreshold: _unset, ...poll } = pollWithWeekly;
    expect(switchLines({ threshold: 85 }, poll)).toEqual({ fiveHour: 85, sevenDay: 85 });
  });

  test("with no dry-run result the lines fall back to cswap's default", () => {
    expect(switchLines({}, undefined)).toEqual({ fiveHour: CSWAP_DEFAULT_THRESHOLD, sevenDay: CSWAP_DEFAULT_THRESHOLD });
  });

  test("a weekly figure past the weekly line reads as over it", () => {
    const beta = accounts[1];
    const line = switchLines(beta, pollWithWeekly).sevenDay;
    expect(barColor(beta.usage!.sevenDay!.pct!, line)).toBe("bg-destructive");
  });
});

describe("shownPct and pctLabel", () => {
  test("a current figure is shown rounded", () => {
    expect(shownPct({ pct: 23.4, resetsAt: LATER }, NOW)).toBe(23.4);
    expect(pctLabel({ pct: 23.4, resetsAt: LATER }, NOW)).toBe("23%");
  });

  test("a window with no figure shows ? rather than 0%", () => {
    expect(shownPct({ pct: null, resetsAt: LATER }, NOW)).toBeNull();
    expect(pctLabel({ pct: null }, NOW)).toBe("?");
    expect(pctLabel(undefined, NOW)).toBe("?");
  });

  test("a figure from a window that has already reset shows ?", () => {
    expect(shownPct({ pct: 95, resetsAt: EARLIER }, NOW)).toBeNull();
    expect(pctLabel({ pct: 95, resetsAt: EARLIER }, NOW)).toBe("?");
  });

  test("a figure without a reset time is shown", () => {
    expect(pctLabel({ pct: 40 }, NOW)).toBe("40%");
  });
});

describe("barColor", () => {
  test("orange below, amber within 15 points of, red at the line", () => {
    expect(barColor(74, 90)).toBe("bg-primary");
    expect(barColor(75, 90)).toBe("bg-amber-500");
    expect(barColor(90, 90)).toBe("bg-destructive");
  });
});

describe("timeLeft", () => {
  test("is worded in days, hours or minutes", () => {
    expect(timeLeft("2026-12-10T12:50:00Z", NOW)).toBe("3d 2h");
    expect(timeLeft("2026-12-07T14:59:00Z", NOW)).toBe("4h 9m");
    expect(timeLeft("2026-12-07T11:02:00Z", NOW)).toBe("12m");
  });

  test("is empty for a past, missing or unreadable time", () => {
    expect(timeLeft(EARLIER, NOW)).toBeNull();
    expect(timeLeft(undefined, NOW)).toBeNull();
    expect(timeLeft("not a date", NOW)).toBeNull();
  });
});

describe("autoSummary", () => {
  const status = (auto: Record<string, any>[]): CswapStatus => ({ list: { activeAccountNumber: 2, accounts }, auto });

  test("a dry run that would switch names both accounts", () => {
    const sw = { event: "switch", from: { number: 2, email: "alpha@example.com" }, to: { number: 3, email: "beta@example.com" } };
    expect(autoSummary(status([pollWithWeekly, sw]), accounts)).toBe("Would switch now: alpha → beta");
  });

  test("an account cswap no longer lists is named from the event", () => {
    const sw = { event: "switch", from: { number: 2 }, to: { number: 9, email: "gamma@example.com" } };
    expect(autoSummary(status([sw]), accounts)).toBe("Would switch now: alpha → gamma");
    const bare = { event: "switch", from: { number: 2 }, to: { number: 9 } };
    expect(autoSummary(status([bare]), accounts)).toBe("Would switch now: alpha → #9");
  });

  test("no-switch reasons are worded, unknown ones quoted", () => {
    expect(autoSummary(status([pollWithWeekly, belowThreshold]), accounts)).toBe(
      "Next switch when usage passes the threshold",
    );
    expect(autoSummary(status([{ event: "no-switch", reason: "cooldown", detail: "4m left" }]), accounts)).toBe(
      "Just switched; waiting out the cooldown · 4m left",
    );
    expect(autoSummary(status([{ event: "no-switch", reason: "active-idle" }]), accounts)).toBe("No switch (active-idle)");
  });

  test("every account at its limit is said so", () => {
    expect(autoSummary(status([{ event: "all-exhausted" }]), accounts)).toBe("All accounts are at their limit");
  });

  test("nothing is said when the dry run gave no outcome", () => {
    expect(autoSummary(status([]), accounts)).toBeNull();
    expect(autoSummary(status([pollWithWeekly]), accounts)).toBeNull();
  });
});

describe("pollEvent", () => {
  test("finds the poll among the dry run's events", () => {
    expect(pollEvent({ list: { accounts }, auto: [belowThreshold, pollWithWeekly] })).toBe(pollWithWeekly);
    expect(pollEvent({ list: { accounts }, auto: [] })).toBeUndefined();
    expect(pollEvent(null)).toBeUndefined();
  });
});
