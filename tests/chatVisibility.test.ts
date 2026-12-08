import { describe, expect, test } from "bun:test";
import { messageIsShown } from "../src/lib/chatVisibility";

const hidden = { showThinking: false, showToolCalls: false };
const all = { showThinking: true, showToolCalls: true };

const assistant = (...content: any[]) => ({ type: "assistant", message: { content } });

describe("messageIsShown", () => {
  test("a tool-only assistant message is dropped while tool calls are hidden", () => {
    const toolOnly = assistant({ type: "tool_use", name: "Bash", input: { command: "ls" } });
    expect(messageIsShown(toolOnly, hidden)).toBe(false);
    expect(messageIsShown(toolOnly, all)).toBe(true);
  });

  test("thinking follows its setting, text always shows", () => {
    const thinking = assistant({ type: "thinking", thinking: "hmm" });
    expect(messageIsShown(thinking, hidden)).toBe(false);
    expect(messageIsShown(thinking, all)).toBe(true);
    expect(messageIsShown(assistant({ type: "thinking", thinking: "" }, { type: "text", text: "Hi" }), hidden)).toBe(true);
    expect(messageIsShown(assistant({ type: "text", text: "  " }), all)).toBe(false);
  });

  test("Telegram replies show even with tool calls hidden", () => {
    const reply = assistant({ type: "tool_use", name: "mcp__plugin_telegram_telegram__reply", input: { text: "hi" } });
    expect(messageIsShown(reply, hidden)).toBe(true);
  });

  test("text Claude Code adds itself, such as a skill's instructions, is dropped", () => {
    // As Claude Code 2.1.337 streams it after the Skill tool loads claude-in-chrome
    const skill = {
      type: "user",
      isSynthetic: true,
      parent_tool_use_id: null,
      message: { role: "user", content: [{ type: "text", text: "# Claude in Chrome browser automation\n\nYou have access to…" }] },
    };
    expect(messageIsShown(skill, all)).toBe(false);
    expect(messageIsShown({ ...skill, isSynthetic: undefined, isMeta: true }, all)).toBe(false);
    expect(messageIsShown({ type: "user", message: { role: "user", content: "a prompt" } }, all)).toBe(true);
  });

  test("bookkeeping messages are dropped", () => {
    expect(messageIsShown({ type: "result", subtype: "success", is_error: false }, all)).toBe(false);
    expect(messageIsShown({ type: "result", subtype: "error_during_execution", is_error: true }, all)).toBe(true);
    expect(messageIsShown({ type: "system", subtype: "init" }, all)).toBe(false);
    expect(messageIsShown({ type: "system", subtype: "thinking_tokens" }, all)).toBe(false);
    expect(messageIsShown({ type: "rate_limit_event" }, all)).toBe(false);
    expect(messageIsShown({ type: "user", isMeta: true, message: { content: "x" } }, all)).toBe(false);
    expect(messageIsShown({ type: "user", message: { content: "typed" } }, all)).toBe(true);
  });

  test("a chat that is mostly tool calls keeps only what draws", () => {
    // The shape that crashed: hundreds of rows that draw nothing.
    const messages = [
      { type: "user", message: { content: "fix the build" } },
      ...Array.from({ length: 300 }, (_, i) => assistant({ type: "tool_use", id: `t${i}`, name: "Bash", input: {} })),
      assistant({ type: "text", text: "Done." }),
      { type: "result", subtype: "success" },
    ];
    expect(messages.filter((m) => messageIsShown(m, hidden)).length).toBe(2);
  });
});
