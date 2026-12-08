import React, { useCallback, useEffect, useState } from "react";
import { Send } from "lucide-react";
import { api, type TelegramBridgeStatus, type TelegramStatus } from "@/lib/api";
import { useTabState } from "@/hooks/useTabState";
import { projectNameFromPath } from "@/lib/projectPaths";
import { cn } from "@/lib/utils";

const POLL_MS = 3_000;

interface View {
  label: string;
  detail: string;
  dot: string;
  live: boolean;
}

function bridgeView(s: TelegramBridgeStatus): View {
  const bot = s.poll.bot ? `@${s.poll.bot}` : "your bot";
  if (s.poll.error) {
    return { label: "Telegram not connected", detail: s.poll.error, dot: "bg-destructive", live: false };
  }
  if (!s.poll.polling) {
    return { label: "Telegram connecting…", detail: `Connecting to ${bot}.`, dot: "bg-amber-500", live: false };
  }
  if (!s.binding) {
    return {
      label: "Telegram · send a prompt",
      detail: `${bot} is connected. Messages go to the chat you send your next prompt in.`,
      dot: "bg-muted-foreground/50",
      live: false,
    };
  }
  const project = projectNameFromPath(s.binding.projectPath);
  const busy = s.working ? " · answering" : s.queued ? ` · ${s.queued} waiting` : "";
  return {
    label: `Telegram · ${project}${busy}`,
    detail: `Messages to ${bot} go to the ${project} chat, and Claude's answers go back.`,
    dot: "bg-green-500",
    live: true,
  };
}

function pluginView(s: TelegramStatus | null): View {
  const project = s?.projectPath ? projectNameFromPath(s.projectPath) : null;
  if (s?.connected) {
    return {
      label: `Telegram · ${project}`,
      detail: `Claude Code's Telegram channel is on in the ${project} chat.`,
      dot: "bg-green-500",
      live: true,
    };
  }
  if (s?.running) {
    return {
      label: s.error ? "Telegram not connected" : "Telegram connecting…",
      detail: s.error ?? "Turning the Telegram channel on.",
      dot: s.error ? "bg-destructive" : "bg-amber-500",
      live: false,
    };
  }
  return {
    label: "Telegram · send a prompt",
    detail: "Telegram connects to the chat you send your next prompt in.",
    dot: "bg-muted-foreground/50",
    live: false,
  };
}

/**
 * Shows whether Telegram messages reach a chat, and which one. Clicking it
 * opens Settings, where Telegram's mode is chosen.
 */
export const TelegramIndicator: React.FC<{ compact?: boolean }> = ({ compact = false }) => {
  const { createSettingsTab } = useTabState();
  const [bridge, setBridge] = useState<TelegramBridgeStatus | null>(null);
  const [plugin, setPlugin] = useState<TelegramStatus | null>(null);

  const refresh = useCallback(async () => {
    try {
      const b = await api.telegramBridgeStatus();
      setBridge(b);
      if (b.mode === "plugin") setPlugin(await api.telegramStatus());
    } catch {
      // Status is best effort; the next poll tries again.
    }
  }, []);

  useEffect(() => {
    refresh();
    const id = window.setInterval(refresh, POLL_MS);
    return () => window.clearInterval(id);
  }, [refresh]);

  const view: View =
    !bridge || bridge.mode === "off"
      ? { label: "Telegram off", detail: "Choose a Telegram mode in Settings › General.", dot: "bg-muted-foreground/50", live: false }
      : bridge.mode === "bridge"
        ? bridgeView(bridge)
        : pluginView(plugin);

  return (
    <button
      onClick={() => createSettingsTab()}
      title={view.detail}
      className={cn(
        "relative flex items-center gap-2 h-8 rounded-lg text-sm hover:bg-accent",
        compact ? "w-8 justify-center" : "w-full px-2.5",
        view.live ? "text-foreground" : "text-muted-foreground hover:text-foreground"
      )}
    >
      <Send className="h-4 w-4" />
      <span className={cn("h-2 w-2 rounded-full flex-shrink-0", compact && "absolute top-1 right-1", view.dot)} />
      {!compact && <span className="truncate">{view.label}</span>}
    </button>
  );
};
