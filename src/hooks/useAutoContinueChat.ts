import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "@/lib/api";
import { useAutoContinue } from "@/hooks/useShowThinking";
import {
  CONTINUE_PROMPT,
  MAX_IMMEDIATE,
  accountsFreeAt,
  continueAt,
  usageLimitStop,
} from "@/lib/autoContinue";

/** A "continue" the chat will send by itself. */
export interface PendingContinue {
  /** When it is sent (ms). */
  at: number;
  /** "switched": another account took over; "reset": waiting for the limit to reset. */
  kind: "switched" | "reset";
  /** cswap's message about the switch, when there was one. */
  note?: string;
  /** A Codex chat: no cswap account switch before continuing. */
  codex?: boolean;
  /** The account's sign-in expired, not its usage. */
  loginExpired?: boolean;
}

/** How often a wait is checked; a timer set hours ahead drifts while the PC sleeps. */
const CHECK_MS = 2_000;

/**
 * Sends "continue" to a chat whose turn ended on a usage limit
 * (lib/autoContinue.ts): at once after `cswap switch --strategy best` finds
 * an account with room, otherwise when the limit resets, switching to the
 * best account first. Sending a prompt yourself, or turning the setting off,
 * drops the wait. Runs while the chat is open in opcode.
 */
export function useAutoContinueChat(messages: any[], isLoading: boolean, send: (prompt: string) => void) {
  const [enabled] = useAutoContinue();
  const [pending, setPending] = useState<PendingContinue | null>(null);
  const wasLoading = useRef(isLoading);
  const immediate = useRef(0);
  const messagesRef = useRef(messages);
  messagesRef.current = messages;
  const sendRef = useRef(send);
  sendRef.current = send;

  // A turn ended: see whether a usage limit stopped it
  useEffect(() => {
    const was = wasLoading.current;
    wasLoading.current = isLoading;
    if (isLoading || !enabled) {
      setPending(null);
      return;
    }
    if (!was) return;
    const stop = usageLimitStop(messagesRef.current);
    if (!stop) {
      immediate.current = 0;
      return;
    }
    let cancelled = false;
    (async () => {
      // Codex has one sign-in and nothing to switch to; a Claude account with
      // an expired sign-in can only be replaced by another account, now
      if (stop.codex && stop.loginExpired) return;
      if (stop.loginExpired) {
        if (stop.telegram || immediate.current >= MAX_IMMEDIATE) return;
        const switched = await api.cswapSwitchBest().catch(() => null);
        if (cancelled || !switched?.switched) return;
        immediate.current += 1;
        setPending({ at: Date.now() + 3_000, kind: "switched", note: switched.message, loginExpired: true });
        return;
      }
      // Codex's limits aren't Claude accounts: wait for the reset Codex names
      if (stop.codex) {
        setPending({ at: continueAt(stop.resetsAt, null, Date.now()), kind: "reset", codex: true });
        return;
      }
      // Telegram prompts are retried on the best account by opcode's bridge
      if (!stop.telegram && immediate.current < MAX_IMMEDIATE) {
        const switched = await api.cswapSwitchBest().catch(() => null);
        if (cancelled) return;
        if (switched?.switched) {
          immediate.current += 1;
          setPending({ at: Date.now() + 3_000, kind: "switched", note: switched.message });
          return;
        }
      }
      const status = await api.getCswapStatus().catch(() => null);
      if (cancelled) return;
      const now = Date.now();
      const free = status ? accountsFreeAt(status.list.accounts, now) : null;
      setPending({ at: continueAt(stop.resetsAt, free, now), kind: "reset" });
    })();
    return () => {
      cancelled = true;
    };
  }, [isLoading, enabled]);

  const fire = useCallback(async (which: PendingContinue) => {
    setPending(null);
    if (which.kind === "reset" && !which.codex) {
      immediate.current = 0;
      // The account that reset may not be the active one
      await api.cswapSwitchBest().catch(() => null);
    }
    sendRef.current(CONTINUE_PROMPT);
  }, []);

  useEffect(() => {
    if (!pending) return;
    const id = window.setInterval(() => {
      if (Date.now() >= pending.at) {
        window.clearInterval(id);
        void fire(pending);
      }
    }, CHECK_MS);
    return () => window.clearInterval(id);
  }, [pending, fire]);

  return {
    pending,
    continueNow: useCallback(() => {
      if (pending) void fire(pending);
    }, [pending, fire]),
    cancel: useCallback(() => setPending(null), []),
  };
}
