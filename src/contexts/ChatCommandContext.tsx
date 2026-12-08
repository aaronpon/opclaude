import { createContext, useContext } from "react";

/**
 * What a chat's replies need to run a command they suggest: the chat's
 * project folder, and a way to put the result in the prompt box. Absent
 * (null) outside a chat, where replies show no Run buttons.
 */
export interface ChatCommandContextValue {
  projectPath: string;
  appendToPrompt: (text: string) => void;
}

export const ChatCommandContext = createContext<ChatCommandContextValue | null>(null);

export function useChatCommands(): ChatCommandContextValue | null {
  return useContext(ChatCommandContext);
}
