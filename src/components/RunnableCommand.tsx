import React, { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { Play, Square, SquareTerminal, CornerDownLeft, MessageSquarePlus, X, Loader2 } from "lucide-react";
import { listen, type UnlistenFn } from "@/lib/tauriEvents";
import { api } from "@/lib/api";
import { useChatCommands } from "@/contexts/ChatCommandContext";
import { runReport } from "@/lib/runnableCommand";
import { cn } from "@/lib/utils";

/** Output kept per run; older text is dropped from the start. */
const MAX_OUTPUT = 200_000;

type RunState =
  | { phase: "idle" }
  | { phase: "running"; runId: string; output: string }
  | { phase: "done"; output: string; code: number | null }
  | { phase: "failed"; error: string };

/**
 * Runs, kept outside the components: the chat list draws only the rows in
 * view, so a block scrolled away is unmounted while its command runs on.
 * Keyed by folder and command, so the block shows the same run when it is
 * drawn again.
 */
interface RunEntry {
  state: RunState;
  subscribers: Set<() => void>;
  unlisten: UnlistenFn | null;
}
const runs = new Map<string, RunEntry>();

function runEntry(key: string): RunEntry {
  let entry = runs.get(key);
  if (!entry) {
    entry = { state: { phase: "idle" }, subscribers: new Set(), unlisten: null };
    runs.set(key, entry);
  }
  return entry;
}

function setRun(key: string, next: RunState | ((s: RunState) => RunState)) {
  const entry = runEntry(key);
  entry.state = typeof next === "function" ? next(entry.state) : next;
  entry.subscribers.forEach((notify) => notify());
}

/** Runs one command from a reply and keeps its output (commands/user_command.rs). */
function useCommandRun(command: string, shell: string) {
  const chat = useChatCommands();
  const key = `${chat?.projectPath ?? ""}\n${shell}\n${command}`;
  const [, redraw] = useReducer((n: number) => n + 1, 0);

  useEffect(() => {
    const entry = runEntry(key);
    entry.subscribers.add(redraw);
    return () => {
      entry.subscribers.delete(redraw);
    };
  }, [key]);

  const setState = useCallback((next: RunState) => setRun(key, next), [key]);

  const start = useCallback(async () => {
    if (!chat) return;
    const entry = runEntry(key);
    entry.unlisten?.();
    const runId = crypto.randomUUID();
    let output = "";
    setRun(key, { phase: "running", runId, output });
    const stopListening = () => {
      entry.unlisten?.();
      entry.unlisten = null;
    };
    entry.unlisten = await listen<any>(`user-command:${runId}`, (event) => {
      const p = event.payload;
      if (p?.kind === "exit") {
        stopListening();
        setRun(key, { phase: "done", output, code: p.code ?? null });
        return;
      }
      output = (output + String(p?.text ?? "")).slice(-MAX_OUTPUT);
      setRun(key, (s) => (s.phase === "running" && s.runId === runId ? { ...s, output } : s));
    });
    try {
      await api.userCommandStart(runId, command, chat.projectPath, shell);
    } catch (e) {
      stopListening();
      setRun(key, { phase: "failed", error: String(e) });
    }
  }, [chat, key, command, shell]);

  return { chat, state: runEntry(key).state, setState, start };
}

const ActionButton: React.FC<{ onClick: () => void; title: string; children: React.ReactNode; className?: string }> = ({
  onClick,
  title,
  children,
  className,
}) => (
  <button
    type="button"
    onClick={onClick}
    title={title}
    className={cn(
      "inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs text-muted-foreground hover:text-foreground hover:bg-accent",
      className
    )}
  >
    {children}
  </button>
);

/** The output under a run, with Stop, input, "Add to prompt" and close. */
const RunPanel: React.FC<{
  command: string;
  shell: string;
  run: ReturnType<typeof useCommandRun>;
}> = ({ command, shell, run }) => {
  const { chat, state, setState, start } = run;
  const [input, setInput] = useState("");
  const outRef = useRef<HTMLPreElement>(null);
  const output = state.phase === "running" || state.phase === "done" ? state.output : "";

  useEffect(() => {
    const el = outRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [output]);

  if (state.phase === "idle" || !chat) return null;

  const sendInput = async () => {
    if (state.phase !== "running") return;
    const text = input;
    setInput("");
    await api.userCommandInput(state.runId, text).catch((e) => console.error("Input failed:", e));
  };

  return (
    <span className="not-prose block my-2 rounded-lg border border-border bg-muted/40 text-xs">
      <span className="flex items-center gap-2 px-2.5 py-1.5 border-b border-border">
        {state.phase === "running" && <Loader2 className="h-3.5 w-3.5 animate-spin text-primary" />}
        <span className="flex-1 truncate text-muted-foreground">
          {state.phase === "running" && "Running in the chat's folder…"}
          {state.phase === "done" && (state.code === null ? "Stopped" : `Finished · exit code ${state.code}`)}
          {state.phase === "failed" && state.error}
        </span>
        {state.phase === "running" && (
          <ActionButton onClick={() => void api.userCommandStop(state.runId)} title="Stop the command">
            <Square className="h-3 w-3" /> Stop
          </ActionButton>
        )}
        {state.phase === "done" && (
          <>
            <ActionButton
              onClick={() => chat.appendToPrompt(runReport(command, state.output, state.code))}
              title="Put the command and its output in the prompt box, to send to Claude"
            >
              <MessageSquarePlus className="h-3 w-3" /> Add to prompt
            </ActionButton>
            <ActionButton onClick={() => void start()} title="Run it again">
              <Play className="h-3 w-3" /> Again
            </ActionButton>
          </>
        )}
        {state.phase !== "running" && (
          <ActionButton onClick={() => setState({ phase: "idle" })} title="Close">
            <X className="h-3 w-3" />
          </ActionButton>
        )}
      </span>
      {(output || state.phase === "running") && (
        <pre ref={outRef} className="m-0 max-h-72 overflow-auto whitespace-pre-wrap break-words px-2.5 py-2 font-mono text-[12px] leading-relaxed text-foreground/90">
          {output || " "}
        </pre>
      )}
      {state.phase === "running" && (
        <span className="flex items-center gap-1 border-t border-border px-2 py-1">
          <input
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                void sendInput();
              }
            }}
            placeholder="Type input for the command and press Enter"
            className="flex-1 bg-transparent px-1 py-0.5 font-mono text-[12px] outline-none placeholder:text-muted-foreground/70"
          />
          <ActionButton onClick={() => void sendInput()} title="Send this line to the command">
            <CornerDownLeft className="h-3 w-3" />
          </ActionButton>
        </span>
      )}
      {state.phase === "failed" && (
        <span className="block px-2.5 pb-1.5 text-muted-foreground">
          <ActionButton
            onClick={() => void api.userCommandOpenTerminal(command, chat.projectPath, shell).catch((e) => console.error(e))}
            title="Open it in a terminal window"
            className="px-0"
          >
            <SquareTerminal className="h-3 w-3" /> Open in a terminal instead
          </ActionButton>
        </span>
      )}
    </span>
  );
};

/**
 * A shell code block from a reply, with Run and "Open in terminal" buttons
 * above it and the run's output below. Outside a chat it is the block alone.
 */
export const RunnableBlock: React.FC<{ command: string; shell: string; children: React.ReactNode }> = ({
  command,
  shell,
  children,
}) => {
  const run = useCommandRun(command, shell);
  if (!run.chat || !command) return <>{children}</>;
  return (
    <div className="not-prose my-2">
      <div className="group relative">
        {children}
        <div className="absolute right-1.5 top-1.5 flex gap-0.5 rounded-md bg-background/80 backdrop-blur-sm opacity-80 group-hover:opacity-100">
          <ActionButton
            onClick={() => void run.start()}
            title={`Run in ${run.chat.projectPath}`}
            className={cn(run.state.phase === "running" && "pointer-events-none opacity-50")}
          >
            <Play className="h-3 w-3" /> Run
          </ActionButton>
          <ActionButton
            onClick={() => void api.userCommandOpenTerminal(command, run.chat!.projectPath, shell).catch((e) => console.error(e))}
            title="Open it in a terminal window (for commands that need a full terminal)"
          >
            <SquareTerminal className="h-3 w-3" />
          </ActionButton>
        </div>
      </div>
      <RunPanel command={command} shell={shell} run={run} />
    </div>
  );
};

/** A Run button after an inline `! command` suggestion, with the output below the line. */
export const RunInline: React.FC<{ command: string; children: React.ReactNode }> = ({ command, children }) => {
  const run = useCommandRun(command, "");
  if (!run.chat) return <>{children}</>;
  return (
    <>
      {children}
      <ActionButton
        onClick={() => void run.start()}
        title={`Run "${command}" in ${run.chat.projectPath}`}
        className={cn("ml-1 align-middle", run.state.phase === "running" && "pointer-events-none opacity-50")}
      >
        <Play className="h-3 w-3" /> Run
      </ActionButton>
      <RunPanel command={command} shell="" run={run} />
    </>
  );
};
