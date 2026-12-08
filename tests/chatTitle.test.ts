import { describe, expect, test } from "bun:test";
import { chatSummary } from "../src/lib/chatTitle";

describe("chatSummary", () => {
  test("keeps one line of the prompt", () => {
    expect(chatSummary("  fix the\n\nlogin   bug ")).toBe("fix the login bug");
  });
  test("drops the Telegram wrapper", () => {
    const prompt = '<telegram user="Flip">\nhi there\n</telegram>\nSent from Telegram; your final message is sent back there as plain text.';
    expect(chatSummary(prompt)).toBe("hi there");
  });
  test("empty gives undefined", () => {
    expect(chatSummary("")).toBeUndefined();
    expect(chatSummary(undefined)).toBeUndefined();
    expect(chatSummary("<x></x>")).toBeUndefined();
  });
  test("long prompts are cut", () => {
    expect(chatSummary("a".repeat(500))!.length).toBe(120);
  });
});
