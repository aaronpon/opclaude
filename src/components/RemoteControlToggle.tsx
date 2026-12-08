import React, { useCallback, useEffect, useRef, useState } from "react";
import { Radio, ExternalLink } from "lucide-react";
import { open as openUrl } from "@tauri-apps/plugin-shell";
import { api, type RemoteControlInfo } from "@/lib/api";
import { useTabState } from "@/hooks/useTabState";
import { projectNameFromPath } from "@/lib/projectPaths";
import { cn } from "@/lib/utils";
import type { Tab } from "@/contexts/TabContext";

const POLL_MS = 3_000;
/** How long to wait before starting a project's server again after a start or a stop */
const RETRY_MS = 30_000;

/** The project folder a tab works in, if it is a chat that has one */
function chatProject(tab: Tab | undefined): string | undefined {
  if (!tab || tab.type !== "chat") return undefined;
  return tab.initialProjectPath || tab.sessionData?.project_path || undefined;
}

/**
 * Remote Control indicator for the sidebar. Remote Control is always on: a
 * `claude remote-control` server runs for the project of every open chat,
 * and one that stops is started again after RETRY_MS (it cannot start in a
 * folder Claude Code does not trust yet; the panel shows why).
 */
export const RemoteControlToggle: React.FC<{ compact?: boolean }> = ({ compact = false }) => {
  const { activeTab, tabs } = useTabState();
  const [servers, setServers] = useState<RemoteControlInfo[]>([]);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);
  const lastStart = useRef(new Map<string, number>());
  const panelRef = useRef<HTMLDivElement>(null);

  const projectPath = chatProject(activeTab);
  const chatProjects = Array.from(new Set(tabs.map(chatProject).filter((p): p is string => !!p)));

  const refresh = useCallback(async () => {
    try {
      setServers(await api.remoteControlStatus());
      setLoaded(true);
    } catch {
      // Status is best effort; the next poll tries again.
    }
  }, []);

  useEffect(() => {
    refresh();
    const id = window.setInterval(refresh, POLL_MS);
    return () => window.clearInterval(id);
  }, [refresh]);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (panelRef.current && !panelRef.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);

  const run = async (action: () => Promise<RemoteControlInfo[]>) => {
    setBusy(true);
    setError(null);
    try {
      setServers(await action());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  // Always on: start a server for each chat's project that has none running.
  // The status poll re-runs this, so a server that stopped is started again.
  useEffect(() => {
    if (!loaded || busy) return;
    const now = Date.now();
    const next = chatProjects.find(
      (path) =>
        !servers.some((s) => s.projectPath === path && s.running) &&
        now - (lastStart.current.get(path) ?? 0) >= RETRY_MS
    );
    if (!next) return;
    lastStart.current.set(next, now);
    run(() => api.startRemoteControl(next));
  }, [loaded, busy, servers, chatProjects.join("|")]);

  const running = servers.filter((s) => s.running);
  const current = servers.find((s) => s.projectPath === projectPath);
  const currentOn = !!current?.running;

  return (
    <div ref={panelRef} className={cn("relative", !compact && "w-full")}>
      <button
        onClick={() => setOpen((v) => !v)}
        className={cn(
          "relative flex items-center gap-2 h-8 rounded-lg text-sm hover:bg-accent",
          compact ? "w-8 justify-center" : "w-full px-2.5",
          running.length ? "text-foreground" : "text-muted-foreground hover:text-foreground"
        )}
        title="Remote Control"
      >
        <Radio className="h-4 w-4" />
        <span
          className={cn(
            "h-2 w-2 rounded-full",
            compact && "absolute top-1 right-1",
            currentOn ? "bg-green-500" : running.length ? "bg-amber-500" : "bg-muted-foreground/50"
          )}
        />
        {!compact && (
          <span className="truncate">
            Remote Control {projectPath && !currentOn ? "starting" : "on"}
            {running.length > 1 && ` · ${running.length} running`}
          </span>
        )}
      </button>

      {open && (
        <div className="absolute bottom-10 left-0 z-50 w-96 rounded-lg border border-border bg-popover text-popover-foreground shadow-xl p-3 space-y-3 text-xs">
          <div className="font-medium text-sm">Remote Control</div>
          <p className="text-muted-foreground">
            Lets you continue in a project from claude.ai/code or the Claude app. It runs on this computer, so keep
            opclaude open and the computer awake.
          </p>

          {projectPath ? (
            <div className="truncate">
              This project: <span className="font-medium">{projectNameFromPath(projectPath)}</span>{" "}
              <span className="text-muted-foreground">{currentOn ? "on" : "starting…"}</span>
            </div>
          ) : (
            <p className="text-muted-foreground">It starts for the project of each chat you open.</p>
          )}

          {error && <p className="text-destructive break-words">{error}</p>}

          {servers.length > 0 && (
            <div className="space-y-2 border-t border-border pt-2">
              {servers.map((s) => (
                <div key={s.projectPath} className="space-y-0.5">
                  <div className="flex items-center gap-2">
                    <span className={cn("h-2 w-2 rounded-full", s.running ? "bg-green-500" : "bg-destructive")} />
                    <span className="flex-1 truncate font-medium">{s.name}</span>
                    {s.url && (
                      <button onClick={() => openUrl(s.url!)} className="flex items-center gap-1 text-primary hover:underline">
                        Open <ExternalLink className="h-3 w-3" />
                      </button>
                    )}
                  </div>
                  {s.lastLine && <p className="text-muted-foreground truncate pl-4" title={s.lastLine}>{s.running ? s.lastLine : `Stopped, starting again: ${s.lastLine}`}</p>}
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
