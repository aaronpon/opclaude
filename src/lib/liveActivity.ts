/**
 * One-line summaries of what a chat's Claude Code process is doing, read from
 * its stream-json messages.
 *
 * - `currentActivity`: the tool call of the running turn that has no result
 *   yet ("Reading api.rs", "Running the build"), or null while the model is
 *   thinking or writing.
 * - `backgroundTasks`: the background tasks Claude Code reports as running.
 *   Claude Code 2.1.337 sends the full list in a `system` message with subtype
 *   `background_tasks_changed` (`tasks[].description`) whenever it changes.
 *   opcode's backend adds a `system` message with subtype
 *   `opcode_process_exited` when the process ends, which empties the list:
 *   tasks of a process that is gone are no longer tracked by anyone.
 */

const MAX = 90;

function clip(text: string, max = MAX): string {
  const line = text.replace(/\s+/g, " ").trim();
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

function baseName(path: unknown): string {
  if (typeof path !== "string" || !path) return "a file";
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

function host(url: unknown): string {
  if (typeof url !== "string") return "a page";
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

/** A short line saying what one tool call does. */
export function describeTool(name: string, input: any = {}): string {
  const i = input ?? {};
  const said = typeof i.description === "string" && i.description.trim() ? i.description.trim() : "";
  switch (name) {
    case "Bash":
    case "PowerShell": {
      const what = said || `Running ${clip(String(i.command ?? "a command").split("\n")[0], 70)}`;
      return clip(i.run_in_background ? `${what} (background)` : what);
    }
    case "Read":
      return clip(`Reading ${baseName(i.file_path)}`);
    case "Edit":
    case "MultiEdit":
      return clip(`Editing ${baseName(i.file_path)}`);
    case "Write":
      return clip(`Writing ${baseName(i.file_path)}`);
    case "NotebookEdit":
      return clip(`Editing ${baseName(i.notebook_path)}`);
    case "Grep":
      return clip(`Searching for ${i.pattern ?? "text"}`);
    case "Glob":
      return clip(`Finding files ${i.pattern ?? ""}`);
    case "WebFetch":
      return clip(`Reading ${host(i.url)}`);
    case "WebSearch":
      return clip(`Searching the web for ${i.query ?? ""}`);
    case "Agent":
    case "Task":
      return clip(said ? `Agent: ${said}` : "Running an agent");
    case "TodoWrite":
      return "Updating the to-do list";
    case "ToolSearch":
      return "Loading tools";
    case "Monitor":
      return clip(said ? `Watching: ${said}` : "Watching for changes");
    case "Skill":
      return clip(`Using the ${i.skill ?? ""} skill`);
    case "AskUserQuestion":
      return "Waiting for your answer";
    default: {
      const mcp = /^mcp__(.+?)__(.+)$/.exec(name);
      if (mcp) {
        const server = mcp[1].replace(/^claude[-_]ai[-_]/, "").replace(/[-_]+/g, " ");
        return clip(`${server}: ${mcp[2].replace(/_/g, " ")}`);
      }
      return clip(said || `Using ${name}`);
    }
  }
}

function blocks(message: any): any[] {
  const content = message?.message?.content;
  return Array.isArray(content) ? content : [];
}

/** A prompt (typed or from Telegram), not a message carrying tool results. */
function isPrompt(message: any): boolean {
  if (message?.type !== "user" || message.isMeta || message.isSynthetic) return false;
  const content = message.message?.content;
  if (typeof content === "string") return true;
  return blocks(message).some((b) => b?.type === "text");
}

/** What the running turn is doing now, or null while the model thinks or writes. */
export function currentActivity(messages: any[]): string | null {
  // Claude Code sends each block of a reply as its own assistant message and
  // the results of parallel calls one by one, so every call since the last
  // prompt is weighed, not only the newest message.
  let start = messages.length;
  while (start > 0 && !isPrompt(messages[start - 1])) start--;
  const calls: any[] = [];
  const answered = new Set<string>();
  for (const m of messages.slice(start)) {
    for (const b of blocks(m)) {
      if (m?.type === "assistant" && b?.type === "tool_use") calls.push(b);
      if (m?.type === "user" && b?.type === "tool_result" && b.tool_use_id) answered.add(b.tool_use_id);
    }
  }
  const pending = calls.filter((c) => !answered.has(c.id));
  if (pending.length === 0) return null;
  const first = describeTool(pending[0].name, pending[0].input);
  return pending.length > 1 ? clip(`${first} (+${pending.length - 1} more)`) : first;
}

/**
 * The working row's label: the running tool call, else the background task
 * the process is waiting on, else null (the row shows a random verb).
 * Claude Code 2.1.337 in `-p` mode keeps the process alive after `result`
 * until its background shells finish, then reports them in another turn
 * (measured: `background_tasks_changed` with the task, `result`, ~40s,
 * `task_notification`, `background_tasks_changed` with `[]`, a second turn),
 * so the chat stays busy all that time with no tool call of its own.
 */
export function workingLabel(activity: string | null, tasks: string[]): string | null {
  if (activity) return activity;
  if (tasks.length === 0) return null;
  const first = `Waiting for ${tasks[0]}`;
  return clip(tasks.length > 1 ? `${first} (+${tasks.length - 1} more)` : first);
}

/** Descriptions of the background tasks running now. */
export function backgroundTasks(messages: any[]): string[] {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m?.type !== "system") continue;
    if (m.subtype === "opcode_process_exited") return [];
    if (m.subtype === "background_tasks_changed") {
      const tasks = Array.isArray(m.tasks) ? m.tasks : [];
      return tasks.map((t: any) => clip(String(t?.description || t?.task_type || "task"), 60));
    }
  }
  return [];
}
