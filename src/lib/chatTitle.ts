const SUMMARY_MAX = 120;

/**
 * One line of a chat's first prompt, for the sidebar. Telegram wrappers and
 * other tags are dropped; an empty prompt gives undefined.
 */
export function chatSummary(prompt: string | null | undefined): string | undefined {
  const text = (prompt ?? "")
    .replace(/Sent from Telegram;[^\n]*/g, " ")
    .replace(/<[^>]+>/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  return text ? text.slice(0, SUMMARY_MAX) : undefined;
}
