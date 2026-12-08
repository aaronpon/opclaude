import { describe, expect, test } from "bun:test";
import { autoSwitchState, describeAutoEvent, fromCswapLine, toCswapLine } from "../src/lib/autoSwitch";

const status = (over: Partial<Parameters<typeof autoSwitchState>[0] & object> = {}) => ({
  enabled: true, running: false, pid: null, startedAt: null, externalPids: [], lastError: null, recent: [], ...over,
});

describe("describeAutoEvent", () => {
  test("switch names both accounts", () => {
    expect(describeAutoEvent({ event: "switch", from: { number: 1, email: "a@x.io" }, to: { number: 2 } }))
      .toBe("Switched a → account 2");
  });
  test("polls and unknown events are skipped", () => {
    expect(describeAutoEvent({ event: "poll" })).toBeNull();
    expect(describeAutoEvent({ event: "something-new" })).toBeNull();
  });
  test("errors carry the message", () => {
    expect(describeAutoEvent({ event: "error", message: "timeout" })).toBe("Error: timeout");
  });
});

describe("autoSwitchState", () => {
  test("reads each state", () => {
    expect(autoSwitchState(null)).toBe("Checking…");
    expect(autoSwitchState(status({ running: true, pid: 4 }))).toBe("Running");
    expect(autoSwitchState(status({ externalPids: [9] }))).toBe("Running in another window");
    expect(autoSwitchState(status())).toBe("Starting…");
    expect(autoSwitchState(status({ enabled: false }))).toBe("Off");
  });
});

describe("switch lines and cswap's 99.9 ceiling", () => {
  test("100 is stored as 99.9, lower lines as they are", () => {
    expect(toCswapLine(100)).toBe(99.9);
    expect(toCswapLine(99.9)).toBe(99.9);
    expect(toCswapLine(85)).toBe(85);
  });
  test("cswap's ceiling shows as 100, lower lines as they are", () => {
    expect(fromCswapLine(99.9)).toBe(100);
    expect(fromCswapLine(99.5)).toBe(99.5);
    expect(fromCswapLine(85)).toBe(85);
  });
});
