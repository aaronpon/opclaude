/** The Telegram plugin's MCP server and reply tool, as Claude Code names them. */
export const TELEGRAM_SERVER = "plugin:telegram:telegram";
export const TELEGRAM_REPLY_TOOL = "mcp__plugin_telegram_telegram__reply";

export interface TelegramMessage {
  user: string;
  text: string;
}

/**
 * A message that came in from Telegram. opcode's bridge sends it to Claude as
 * a prompt that starts with a `<telegram user="…">` tag (see
 * telegram_bridge_core.rs); the plugin's channel records it as a meta user
 * prompt with the text inside a `<channel …>` tag.
 */
export function telegramMessage(message: any): TelegramMessage | null {
  if (message?.type !== "user") return null;
  const content = message.message?.content;
  const raw =
    typeof content === "string"
      ? content
      : Array.isArray(content)
        ? content.filter((c: any) => c.type === "text").map((c: any) => c.text).join("\n")
        : "";
  const bridged = raw.match(/^<telegram\b([^>]*)>\n?([\s\S]*?)\n?<\/telegram>/);
  const fromChannel =
    message.origin?.kind === "channel" && message.origin?.server === TELEGRAM_SERVER
      ? raw.match(/<channel\b([^>]*)>([\s\S]*?)<\/channel>/)
      : null;
  const match = bridged ?? fromChannel;
  if (!match) return null;
  const user = match[1].match(/\buser="([^"]*)"/)?.[1] ?? "Telegram";
  return { user, text: match[2].trim() };
}
