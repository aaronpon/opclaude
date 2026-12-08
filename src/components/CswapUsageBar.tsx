import React, { useEffect, useRef, useState } from "react";
import { RefreshCw, ArrowRightLeft, ChevronUp } from "lucide-react";
import { api, type AutoSwitchStatus, type CswapWindow } from "@/lib/api";
import { listen } from "@tauri-apps/api/event";
import { autoSwitchState, describeAutoEvent } from "@/lib/autoSwitch";
import { useCswapStatus } from "@/hooks/useCswapStatus";
import { autoSummary, barColor, pctLabel, pollEvent, shortEmail, shownPct, switchLines, timeLeft } from "@/lib/cswapUsage";
import { cn } from "@/lib/utils";

const UsageRow: React.FC<{ label: string; window?: CswapWindow; threshold: number }> = ({ label, window, threshold }) => {
  const pct = shownPct(window);
  const resets = timeLeft(window?.resetsAt);
  return (
    <div className="flex items-center gap-2 text-xs">
      <span className="w-6 text-muted-foreground">{label}</span>
      <div className="relative h-1.5 flex-1 rounded-full bg-muted overflow-hidden">
        {pct !== null && (
          <div className={cn("h-full rounded-full", barColor(pct, threshold))} style={{ width: `${Math.min(pct, 100)}%` }} />
        )}
        <div className="absolute top-0 h-full w-px bg-foreground/40" style={{ left: `${threshold}%` }} title={`Switches at ${threshold}%`} />
      </div>
      <span className="w-9 text-right tabular-nums">{pctLabel(window)}</span>
      <span className="w-14 text-right text-muted-foreground tabular-nums">{resets ?? ""}</span>
    </div>
  );
};

/**
 * Status bar along the bottom of the window with claude-swap usage at its
 * right end. Click it for every account's 5-hour and 7-day usage, the
 * auto-switch threshold and what auto-switch would do next.
 */
export const CswapUsageBar: React.FC = () => {
  const { status, error, loading, refresh } = useCswapStatus();
  const [open, setOpen] = useState(false);
  const [lastSwitch, setLastSwitch] = useState<{ to: string; at: Date } | null>(null);
  const previousActive = useRef<number | undefined>(undefined);
  const panelRef = useRef<HTMLDivElement>(null);
  const [auto, setAuto] = useState<AutoSwitchStatus | null>(null);
  const [switching, setSwitching] = useState<number | null>(null);
  const [switchError, setSwitchError] = useState<string | null>(null);

  // A switch made by opcode's auto-switch shows at once, not at the next poll
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listen("autoswitch-switched", () => refresh()).then((fn) => (unlisten = fn)).catch(() => {});
    return () => unlisten?.();
  }, [refresh]);

  useEffect(() => {
    if (!open) return;
    const load = () => api.autoswitchStatus().then(setAuto).catch(() => {});
    load();
    const id = window.setInterval(load, 5_000);
    return () => window.clearInterval(id);
  }, [open]);

  const switchTo = async (account: number) => {
    setSwitching(account);
    setSwitchError(null);
    try {
      await api.cswapSwitchTo(account);
      await refresh();
    } catch (e) {
      setSwitchError(String(e));
    } finally {
      setSwitching(null);
    }
  };

  useEffect(() => {
    const active = status?.list.accounts.find((a) => a.active);
    if (previousActive.current !== undefined && active && active.number !== previousActive.current) {
      setLastSwitch({ to: shortEmail(active.email), at: new Date() });
    }
    previousActive.current = active?.number;
  }, [status]);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (panelRef.current && !panelRef.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);

  const accounts = status?.list.accounts ?? [];
  const active = accounts.find((a) => a.active);
  const poll = pollEvent(status);
  const globalLines = switchLines({}, poll);
  const summary = status ? autoSummary(status, accounts) : null;

  return (
    <div className="relative h-7 flex-shrink-0 border-t border-border bg-card flex items-center justify-between px-2 text-xs select-none">
      <span />
      <div ref={panelRef} className="relative">
        <button
          onClick={() => setOpen((v) => !v)}
          className="flex items-center gap-2 h-6 px-2 rounded-md hover:bg-accent text-muted-foreground hover:text-foreground"
          title="claude-swap accounts"
        >
          <span className={cn("h-2 w-2 rounded-full", error ? "bg-destructive" : "bg-primary")} />
          {error ? (
            <span>cswap unavailable</span>
          ) : active ? (
            <>
              <span className="text-foreground">{shortEmail(active.email)}</span>
              <span className="tabular-nums">5h {pctLabel(active.usage?.fiveHour)}</span>
              <span className="tabular-nums">7d {pctLabel(active.usage?.sevenDay)}</span>
            </>
          ) : (
            <span>Loading accounts…</span>
          )}
          <ChevronUp className={cn("h-3 w-3 transition-transform", open && "rotate-180")} />
        </button>

        {open && (
          <div className="absolute bottom-8 right-0 z-50 w-96 rounded-lg border border-border bg-popover text-popover-foreground shadow-xl p-3 space-y-3">
            <div className="flex items-center justify-between">
              <span className="font-medium text-sm">Accounts</span>
              <button onClick={refresh} className="p-1 rounded hover:bg-accent text-muted-foreground" title="Refresh">
                <RefreshCw className={cn("h-3.5 w-3.5", loading && "animate-spin")} />
              </button>
            </div>

            {error && <p className="text-xs text-destructive break-words">{error}</p>}

            {accounts.map((account) => (
              <div key={account.number} className={cn("rounded-md p-2 space-y-1.5", account.active ? "bg-accent" : "bg-muted/40")}>
                <div className="flex items-center gap-2 text-xs">
                  <span className="text-muted-foreground tabular-nums">{account.number}</span>
                  <span className="truncate flex-1">{account.email}</span>
                  {account.plan?.label && <span className="text-muted-foreground">{account.plan.label}</span>}
                  {account.active ? (
                    <span className="text-primary font-medium">active</span>
                  ) : (
                    <button
                      onClick={() => switchTo(account.number)}
                      disabled={switching !== null}
                      className="h-5 px-1.5 rounded border border-border text-muted-foreground hover:text-foreground hover:bg-accent disabled:opacity-50"
                      title={`cswap switch ${account.number}`}
                    >
                      {switching === account.number ? "Switching…" : "Switch"}
                    </button>
                  )}
                </div>
                <UsageRow label="5h" window={account.usage?.fiveHour} threshold={switchLines(account, poll).fiveHour} />
                <UsageRow label="7d" window={account.usage?.sevenDay} threshold={switchLines(account, poll).sevenDay} />
              </div>
            ))}

            <div className="border-t border-border pt-2 space-y-1 text-xs text-muted-foreground">
              <div className="flex items-center gap-1.5">
                <ArrowRightLeft className="h-3.5 w-3.5" />
                <span>
                  Auto-switch at {globalLines.fiveHour}% (5h)
                  {globalLines.sevenDay !== globalLines.fiveHour && ` · ${globalLines.sevenDay}% (7d)`}
                </span>
              </div>
              {summary && <p>{summary}</p>}
              {lastSwitch && (
                <p>
                  Switched to {lastSwitch.to} at {lastSwitch.at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
                </p>
              )}
              {switchError && <p className="text-destructive break-words">{switchError}</p>}
              <p>
                Auto-switch: {autoSwitchState(auto)}
                {(() => {
                  const last = [...(auto?.recent ?? [])].reverse().map(describeAutoEvent).find(Boolean);
                  return auto?.running && last ? ` · ${last}` : "";
                })()}
              </p>
              {auto?.lastError && <p className="text-destructive break-words">{auto.lastError}</p>}
              <p className="opacity-70">Change the percentages in Settings.</p>
            </div>
          </div>
        )}
      </div>
    </div>
  );
};
