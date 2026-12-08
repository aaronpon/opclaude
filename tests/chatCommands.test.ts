import { describe, expect, test } from "bun:test";
import { isClearCommand } from "../src/lib/chatCommands";

describe("isClearCommand", () => {
  test("matches /clear alone", () => {
    expect(isClearCommand("/clear")).toBe(true);
    expect(isClearCommand("  /clear  ")).toBe(true);
    expect(isClearCommand("/CLEAR")).toBe(true);
  });
  test("leaves other prompts alone", () => {
    expect(isClearCommand("/clear the cache please")).toBe(false);
    expect(isClearCommand("please /clear")).toBe(false);
    expect(isClearCommand("/clearance")).toBe(false);
  });
});
