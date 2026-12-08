import { describe, expect, test } from "bun:test";
import { formatElapsed } from "../src/components/WorkingIndicator";

describe("formatElapsed", () => {
  test("seconds, then minutes with padded seconds", () => {
    expect(formatElapsed(0)).toBe("0s");
    expect(formatElapsed(8_900)).toBe("8s");
    expect(formatElapsed(65_000)).toBe("1m 05s");
    expect(formatElapsed(-5)).toBe("0s");
  });
});
