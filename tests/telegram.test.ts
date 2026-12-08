import { describe, expect, test } from "bun:test";
import { telegramMessage } from "../src/lib/telegram";

describe("telegramMessage", () => {
  test("reads a message the opcode bridge sent", () => {
    const prompt =
      '<telegram user="TheFlippist">\nHi there\n</telegram>\nSent from Telegram; your final message is sent back there as plain text.';
    expect(telegramMessage({ type: "user", message: { content: [{ type: "text", text: prompt }] } })).toEqual({
      user: "TheFlippist",
      text: "Hi there",
    });
    // As the transcript stores a typed prompt: plain string content.
    expect(telegramMessage({ type: "user", message: { content: prompt } })?.text).toBe("Hi there");
  });

  test("reads a message from the plugin's channel", () => {
    const message = {
      type: "user",
      isMeta: true,
      origin: { kind: "channel", server: "plugin:telegram:telegram" },
      message: {
        content:
          '<channel source="plugin:telegram:telegram" chat_id="1" message_id="2" user="ann" ts="x">\nHello\n</channel>',
      },
    };
    expect(telegramMessage(message)).toEqual({ user: "ann", text: "Hello" });
  });

  test("ignores everything else", () => {
    expect(telegramMessage({ type: "assistant", message: { content: "<telegram user=\"x\">a</telegram>" } })).toBeNull();
    expect(telegramMessage({ type: "user", message: { content: "please explain <telegram user=\"x\">a</telegram>" } })).toBeNull();
    // A channel tag without the channel origin is just text someone typed.
    expect(telegramMessage({ type: "user", message: { content: '<channel user="x">a</channel>' } })).toBeNull();
    expect(telegramMessage({ type: "user", message: { content: [{ type: "tool_result", content: "x" }] } })).toBeNull();
  });
});
