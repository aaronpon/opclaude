import React, { useEffect, useState } from "react";
import { cn } from "@/lib/utils";

/** Claude Code's spinner glyphs, played forwards then back. */
const GLYPHS = ["·", "✢", "✳", "✶", "✻", "✽"];
const FRAMES = [...GLYPHS, ...GLYPHS.slice(1, -1).reverse()];
const FRAME_MS = 120;
const VERBS = ["Thinking", "Working", "Pondering", "Cogitating", "Brewing", "Musing", "Crafting", "Computing"];

/** "8s", "1m 05s" */
export function formatElapsed(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s}s`;
  return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
}

/**
 * One-line "Claude is working" row in the style of Claude Code's terminal
 * spinner: a small cycling star, a verb (or what the turn is doing, cut to
 * one line) and the time so far. Mount it when a
 * turn starts; the time counts from then.
 */
export const WorkingIndicator: React.FC<{ label?: string; hint?: string; className?: string }> = ({
  label,
  hint,
  className,
}) => {
  const [start] = useState(() => Date.now());
  const [verb] = useState(() => VERBS[Math.floor(Math.random() * VERBS.length)]);
  const [tick, setTick] = useState(0);

  useEffect(() => {
    const id = window.setInterval(() => setTick((t) => t + 1), FRAME_MS);
    return () => window.clearInterval(id);
  }, []);

  const elapsed = formatElapsed(Date.now() - start);
  return (
    <div className={cn("flex items-center gap-2 h-6 text-sm select-none", className)} role="status" aria-live="polite">
      <span className="w-4 shrink-0 text-center text-primary leading-none" aria-hidden>
        {FRAMES[tick % FRAMES.length]}
      </span>
      <span className="min-w-0 truncate text-foreground/80" title={label}>{label ?? `${verb}…`}</span>
      <span className="shrink-0 whitespace-nowrap text-muted-foreground text-xs">
        ({elapsed}
        {hint ? ` · ${hint}` : ""})
      </span>
    </div>
  );
};
