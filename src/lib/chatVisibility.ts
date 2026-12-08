import { telegramMessage, TELEGRAM_REPLY_TOOL } from "@/lib/telegram";

export interface ChatDisplayPrefs {
  showThinking: boolean;
  showToolCalls: boolean;
}

/**
 * Whether StreamMessage draws anything for this message. The chat list keeps
 * only these: a row that draws nothing measures 0px, and a long run of them
 * makes the list's height measurements update each other until React stops
 * with "Maximum update depth exceeded" (#185).
 *
 * User messages pass here; the chat list's own filter drops tool results.
 */
export function messageIsShown(message: any, prefs: ChatDisplayPrefs): boolean {
  if (telegramMessage(message)) return true;
  if (message?.isMeta && !message.leafUuid && !message.summary) return false;
  // Text Claude Code adds itself, such as a skill's instructions after the
  // Skill tool runs ("# Claude in Chrome browser automation…"). Claude Code
  // 2.1.337 streams it as a user message with `isSynthetic: true` and saves
  // it in the transcript with `isMeta: true`.
  if (message?.type === "user" && message.isSynthetic) return false;
  switch (message?.type) {
    case "summary":
      return !!(message.leafUuid && message.summary);
    case "system":
      // Claude Code's start-up message (session id, model, tool list) is
      // read by the chat for its model and session id but not drawn: the
      // Claude app shows nothing for it.
      return false;
    case "result":
      return !!(message.is_error || message.subtype?.includes("error"));
    case "user":
      return true;
    case "assistant": {
      const content = message.message?.content;
      if (!Array.isArray(content)) return false;
      return content.some(
        (c: any) =>
          (c.type === "text" && (typeof c.text !== "string" || c.text.trim() !== "")) ||
          (c.type === "thinking" && prefs.showThinking) ||
          (c.type === "tool_use" && (prefs.showToolCalls || c.name === TELEGRAM_REPLY_TOOL))
      );
    }
    default:
      return false;
  }
}
