/**
 * Which parts of a chat reply get a Run button: fenced code blocks in a shell
 * language, and inline `! command` suggestions (how Claude Code asks you to
 * run something yourself, such as `! gcloud auth login`). The backend
 * (commands/user_command.rs) picks the shell from the block's language.
 */

const SHELL_LANGUAGES = new Set([
  "sh", "bash", "shell", "zsh", "console", "shellsession", "terminal",
  "powershell", "ps1", "pwsh", "ps",
  "cmd", "bat", "batch",
]);

/** The shell hint for a code block's language, or null when it is not a shell block. */
export function runnableShell(language: string | null | undefined): string | null {
  const lang = (language ?? "").trim().toLowerCase();
  return SHELL_LANGUAGES.has(lang) ? lang : null;
}

// A prompt at the start of a line: "$ ", "> ", "PS> ", "PS C:\dir> ", "! "
const PROMPT = /^\s*(?:PS(?: [^>\n]*)?>|\$|>|!)\s+/;

/**
 * The command in a shell code block. Prompt characters at the start of
 * lines are removed. When some lines have a prompt and others don't, the
 * lines without one are the program's output, and only the prompted lines
 * are kept.
 */
export function commandFromBlock(text: string): string {
  const lines = text.replace(/\r\n/g, "\n").replace(/\n+$/, "").split("\n");
  const prompted = lines.filter((l) => PROMPT.test(l));
  const keep = prompted.length > 0 && prompted.length < lines.filter((l) => l.trim()).length ? prompted : lines;
  return keep.map((l) => l.replace(PROMPT, "")).join("\n").trim();
}

/** The command in an inline `! command` suggestion, or null. */
export function inlineBangCommand(text: string): string | null {
  const m = /^!\s*(\S[\s\S]*)$/.exec(text.trim());
  return m ? m[1].trim() : null;
}

/** Text for the prompt box after a run, with the output cut to its last `max` characters. */
export function runReport(command: string, output: string, code: number | null, max = 4000): string {
  const out = output.replace(/\s+$/, "");
  const clipped = out.length > max ? `…${out.slice(out.length - max)}` : out;
  const status = code === null ? "It was stopped." : `Exit code ${code}.`;
  return `I ran this command:\n\`\`\`\n${command}\n\`\`\`\nOutput:\n\`\`\`\n${clipped || "(no output)"}\n\`\`\`\n${status}`;
}
