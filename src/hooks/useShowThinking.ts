import { useCallback, useEffect, useState } from "react";

const CHANGE_EVENT = "opcode:chat-pref-changed";

/**
 * An on/off chat display preference, stored in opcode only (not in Claude
 * Code's settings) and applied immediately to every open chat.
 */
function useChatPref(key: string, fallback: boolean): [boolean, (on: boolean) => void] {
  const read = () => {
    const stored = localStorage.getItem(key);
    return stored === null ? fallback : stored === "true";
  };
  const [value, setValue] = useState<boolean>(read);

  useEffect(() => {
    const sync = () => setValue(read());
    window.addEventListener(CHANGE_EVENT, sync);
    window.addEventListener("storage", sync);
    return () => {
      window.removeEventListener(CHANGE_EVENT, sync);
      window.removeEventListener("storage", sync);
    };
  }, [key]);

  const update = useCallback(
    (next: boolean) => {
      localStorage.setItem(key, String(next));
      window.dispatchEvent(new Event(CHANGE_EVENT));
    },
    [key]
  );

  return [value, update];
}

/** Whether chat shows Claude's thinking blocks. Off by default. */
export function useShowThinking(): [boolean, (show: boolean) => void] {
  return useChatPref("opcode.showThinking", false);
}

/** Whether chat shows tool calls (Bash, Read, Edit, …). Off by default. */
export function useShowToolCalls(): [boolean, (show: boolean) => void] {
  return useChatPref("opcode.showToolCalls", false);
}

/**
 * Whether a chat stopped by a usage limit is sent "continue" by itself, on
 * another account at once or when the limit resets (lib/autoContinue.ts).
 * On by default.
 */
export function useAutoContinue(): [boolean, (on: boolean) => void] {
  return useChatPref("opcode.autoContinue", true);
}
