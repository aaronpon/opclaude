/** Whether a prompt is the /clear command (and nothing else). */
export function isClearCommand(prompt: string): boolean {
  return /^\/clear\s*$/i.test(prompt.trim());
}
