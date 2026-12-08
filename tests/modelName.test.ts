import { describe, expect, test } from "bun:test";
import { modelDisplayName } from "../src/lib/modelName";

describe("modelDisplayName", () => {
  test("reads Claude Code model ids", () => {
    expect(modelDisplayName("claude-haiku-5-5")).toBe("Haiku 5.5");
    expect(modelDisplayName("claude-opus-5-5[1m]")).toBe("Opus 5.5");
    expect(modelDisplayName("claude-fable-5-2")).toBe("Fable 5.2");
    expect(modelDisplayName("claude-sonnet-4-5-20250929")).toBe("Sonnet 4.5");
  });
  test("leaves other ids alone", () => {
    expect(modelDisplayName("gpt-something")).toBe("gpt-something");
  });
});
