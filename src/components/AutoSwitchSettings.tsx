import React, { useCallback, useEffect, useState } from "react";
import { api, type AutoSwitchSettings as Settings, type AutoSwitchStatus } from "@/lib/api";
import { refreshCswapStatus } from "@/hooks/useCswapStatus";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { SelectComponent } from "@/components/ui/select";
import { autoSwitchState, describeAutoEvent, fromCswapLine, toCswapLine } from "@/lib/autoSwitch";

const POLL_MS = 5_000;

const STRATEGIES = [
  { value: "best", label: "Most quota left" },
  { value: "weekly-first", label: "Weekly reset soonest" },
  { value: "consume-first", label: "Use expiring quota first" },
  { value: "priority-consume-first", label: "By account priority" },
];

function inRange(value: number, min: number, max: number): boolean {
  return Number.isFinite(value) && value >= min && value <= max;
}

/**
 * Settings section for the claude-swap auto-switch opcode runs: on or off,
 * the usage percentages it switches at, and how it picks the next account.
 * The percentages are cswap's own settings, shared with `cswap auto`.
 */
export const AutoSwitchSettings: React.FC = () => {
  const [status, setStatus] = useState<AutoSwitchStatus | null>(null);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [threshold, setThreshold] = useState("");
  const [weekly, setWeekly] = useState("");
  const [strategy, setStrategy] = useState("best");
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null);

  const refresh = useCallback(async () => {
    try {
      setStatus(await api.autoswitchStatus());
    } catch {
      // The next poll tries again.
    }
  }, []);

  useEffect(() => {
    refresh();
    const id = window.setInterval(refresh, POLL_MS);
    return () => window.clearInterval(id);
  }, [refresh]);

  useEffect(() => {
    api
      .autoswitchGetSettings()
      .then((s) => {
        setSettings(s);
        setThreshold(String(fromCswapLine(s.threshold)));
        setWeekly(s.weeklyThreshold == null ? "" : String(fromCswapLine(s.weeklyThreshold)));
        setStrategy(s.strategy || "best");
      })
      .catch((e) => setMessage({ text: String(e), error: true }));
  }, []);

  const setEnabled = async (enabled: boolean, takeOver = false) => {
    setMessage(null);
    try {
      setStatus(await api.autoswitchSetEnabled(enabled, takeOver));
    } catch (e) {
      setMessage({ text: String(e), error: true });
    }
  };

  // The boxes go up to 100; cswap stores 100 as its own ceiling, 99.9
  const shownT = Number(threshold);
  const shownW = weekly.trim() === "" ? null : Number(weekly);
  const valid = inRange(shownT, 40, 100) && (shownW === null || inRange(shownW, 50, 100));
  const t = toCswapLine(shownT);
  const w = shownW === null ? null : toCswapLine(shownW);
  const changed =
    !!settings &&
    (t !== settings.threshold || w !== (settings.weeklyThreshold ?? null) || strategy !== settings.strategy);

  const save = async () => {
    setSaving(true);
    setMessage(null);
    try {
      const s = await api.autoswitchSaveSettings(t, w, strategy);
      setSettings(s);
      setMessage({ text: "Saved. Auto-switch uses the new settings now.", error: false });
      refreshCswapStatus();
      refresh();
    } catch (e) {
      setMessage({ text: String(e), error: true });
    } finally {
      setSaving(false);
    }
  };

  const external = status?.externalPids ?? [];
  const lastEvent = [...(status?.recent ?? [])].reverse().map(describeAutoEvent).find(Boolean);

  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-0.5 flex-1">
          <Label htmlFor="autoswitch-enabled">Switch accounts automatically</Label>
          <p className="text-caption text-muted-foreground">
            opclaude runs <code>cswap auto</code> and moves to another claude-swap account when the active one reaches the
            usage below. Running chats pick the new account up on their next message.
          </p>
          <p className="text-caption text-muted-foreground">
            {autoSwitchState(status)}
            {status?.running && lastEvent ? ` · ${lastEvent}` : ""}
          </p>
        </div>
        <Switch
          id="autoswitch-enabled"
          checked={status?.enabled ?? true}
          disabled={status === null}
          onCheckedChange={(on) => setEnabled(on)}
        />
      </div>

      {status?.enabled && !status.running && external.length > 0 && (
        <div className="flex items-center justify-between gap-3 rounded-md border border-border bg-muted/40 p-3 text-sm">
          <span className="text-muted-foreground">
            <code>cswap auto</code> is already running in another window (pid {external.join(", ")}). Two would switch
            independently, so opclaude waits.
          </span>
          <Button size="sm" variant="outline" onClick={() => setEnabled(true, true)}>
            Run it here
          </Button>
        </div>
      )}

      {status?.lastError && <p className="text-caption text-destructive break-words">{status.lastError}</p>}

      <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
        <div className="space-y-1.5">
          <Label htmlFor="autoswitch-threshold">Switch at (5-hour usage)</Label>
          <div className="flex items-center gap-2">
            <Input
              id="autoswitch-threshold"
              type="number"
              min={40}
              max={100}
              step={1}
              value={threshold}
              onChange={(e) => setThreshold(e.target.value)}
              className="w-24"
            />
            <span className="text-sm text-muted-foreground">%</span>
          </div>
          <p className="text-caption text-muted-foreground">40–100; 100 uses the account until it is full</p>
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="autoswitch-weekly">Switch at (weekly usage)</Label>
          <div className="flex items-center gap-2">
            <Input
              id="autoswitch-weekly"
              type="number"
              min={50}
              max={100}
              step={1}
              placeholder={threshold || "same"}
              value={weekly}
              onChange={(e) => setWeekly(e.target.value)}
              className="w-24"
            />
            <span className="text-sm text-muted-foreground">%</span>
          </div>
          <p className="text-caption text-muted-foreground">50–100; empty uses the 5-hour figure</p>
        </div>
        <div className="space-y-1.5">
          <Label>Next account</Label>
          <SelectComponent className="w-full" value={strategy} onValueChange={setStrategy} options={STRATEGIES} />
        </div>
      </div>

      <div className="flex items-center gap-3">
        <Button size="sm" onClick={save} disabled={!settings || !valid || !changed || saving}>
          {saving ? "Saving…" : "Save switch settings"}
        </Button>
        {!valid && <span className="text-caption text-destructive">Use 40–100 for 5-hour and 50–100 for weekly.</span>}
        {message && (
          <span className={message.error ? "text-caption text-destructive" : "text-caption text-muted-foreground"}>
            {message.text}
          </span>
        )}
      </div>
    </div>
  );
};
