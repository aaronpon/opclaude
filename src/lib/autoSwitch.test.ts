import { describe, expect, test } from "bun:test";
import type { AutoSwitchStatus } from "./api";
import { CSWAP_MAX_LINE, autoSwitchState, describeAutoEvent, fromCswapLine, toCswapLine } from "./autoSwitch";

const status = (over: Partial<AutoSwitchStatus>): AutoSwitchStatus => ({
  enabled: true,
  running: false,
  pid: null,
  startedAt: null,
  externalPids: [],
  lastError: null,
  recent: [],
  ...over,
});

describe("describeAutoEvent", () => {
  test("a switch names both accounts by the part of the email before @", () => {
    expect(
      describeAutoEvent({ event: "switch", from: { number: 2, email: "alpha@example.com" }, to: { number: 3, email: "beta@example.com" } }),
    ).toBe("Switched alpha → beta");
  });

  test("an account without an email is named by number", () => {
    expect(describeAutoEvent({ event: "switch", from: { number: 2 }, to: { number: 3 } })).toBe("Switched account 2 → account 3");
  });

  test("other kinds that matter are worded", () => {
    expect(describeAutoEvent({ event: "all-exhausted" })).toBe("Every account is at its limit");
    expect(describeAutoEvent({ event: "account-quarantined", number: 3 })).toBe("An account needs a new login (cswap add)");
    expect(describeAutoEvent({ event: "error", message: "network down" })).toBe("Error: network down");
  });

  test("routine and unknown kinds are skipped, as cswap's contract asks", () => {
    expect(describeAutoEvent({ event: "poll", threshold: 90 })).toBeNull();
    expect(describeAutoEvent({ event: "no-switch", reason: "below-threshold" })).toBeNull();
    expect(describeAutoEvent({ event: "sleep" })).toBeNull();
    expect(describeAutoEvent({ event: "some-future-kind" })).toBeNull();
  });
});

describe("autoSwitchState", () => {
  test("reads each state in a few words", () => {
    expect(autoSwitchState(null)).toBe("Checking…");
    expect(autoSwitchState(status({ running: true, pid: 42 }))).toBe("Running");
    expect(autoSwitchState(status({ externalPids: [7] }))).toBe("Running in another window");
    expect(autoSwitchState(status({}))).toBe("Starting…");
    expect(autoSwitchState(status({ enabled: false }))).toBe("Off");
  });

  test("a loop running here wins over one elsewhere", () => {
    expect(autoSwitchState(status({ running: true, externalPids: [7] }))).toBe("Running");
  });
});

describe("switch lines between the settings page and cswap", () => {
  test("100 is stored as cswap's ceiling and reads back as 100", () => {
    expect(toCswapLine(100)).toBe(CSWAP_MAX_LINE);
    expect(fromCswapLine(CSWAP_MAX_LINE)).toBe(100);
  });

  test("other lines pass through unchanged both ways", () => {
    for (const pct of [50, 85, 97, 99.5, 99.9 - 0.1]) {
      expect(fromCswapLine(toCswapLine(pct))).toBe(pct);
    }
  });
});
