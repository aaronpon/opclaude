import React, { useEffect, useState } from "react";
import { TimerReset } from "lucide-react";
import type { PendingContinue } from "@/hooks/useAutoContinueChat";
import { formatContinueTime, formatWait } from "@/lib/autoContinue";

/**
 * One line under a chat stopped by a usage limit: when it will continue by
 * itself, with "Continue now" and "Cancel".
 */
export const AutoContinueNotice: React.FC<{
  pending: PendingContinue;
  onContinueNow: () => void;
  onCancel: () => void;
}> = ({ pending, onContinueNow, onCancel }) => {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 10_000);
    return () => window.clearInterval(id);
  }, []);

  const reason = pending.loginExpired ? "Sign-in expired." : "Usage limit reached.";
  const text =
    pending.kind === "switched"
      ? `${reason} ${pending.note ? `${pending.note.replace(/\.?$/, ".")} ` : "Switched account. "}Continuing…`
      : `Usage limit reached. Continuing at ${formatContinueTime(pending.at, now)} (${formatWait(pending.at - now)}).`;

  return (
    <div className="flex items-center gap-2 min-h-6 text-xs text-muted-foreground select-none" role="status">
      <TimerReset className="h-3.5 w-3.5 shrink-0 text-primary" aria-hidden />
      <span className="min-w-0 truncate" title={text}>{text}</span>
      <button className="shrink-0 underline underline-offset-2 hover:text-foreground" onClick={onContinueNow}>
        Continue now
      </button>
      <button className="shrink-0 underline underline-offset-2 hover:text-foreground" onClick={onCancel}>
        Cancel
      </button>
    </div>
  );
};
