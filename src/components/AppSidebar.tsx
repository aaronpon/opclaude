import React, { useEffect, useState } from "react";
import {
  FolderOpen,
  Bot,
  BarChart3,
  Network,
  FileText,
  Settings as SettingsIcon,
  PanelLeftClose,
  PanelLeftOpen,
  X,
  Loader2,
  AlertCircle,
  SquareTerminal,
} from "lucide-react";
import { useTabState } from "@/hooks/useTabState";
import { isPageTab, type Tab } from "@/contexts/TabContext";
import { chatSummary } from "@/lib/chatTitle";
import { useCswapStatus } from "@/hooks/useCswapStatus";
import { projectNameFromPath } from "@/lib/projectPaths";
import { RemoteControlToggle } from "@/components/RemoteControlToggle";
import { TelegramIndicator } from "@/components/TelegramIndicator";
import { cn } from "@/lib/utils";

const COLLAPSED_KEY = "opcode.sidebarCollapsed";

/** The sidebar's name for an open chat: its first prompt, else the tab's title. */
function tabLabel(tab: Tab): string {
  if (tab.type !== "chat") return tab.title;
  return tab.summary || chatSummary(tab.sessionData?.first_message) || (/^Chat \d+$/.test(tab.title) ? "New session" : tab.title);
}

const NavItem: React.FC<{
  icon: React.ReactNode;
  label: string;
  collapsed: boolean;
  onClick: () => void;
  accent?: boolean;
  active?: boolean;
}> = ({ icon, label, collapsed, onClick, accent, active }) => (
  <button
    onClick={onClick}
    title={collapsed ? label : undefined}
    className={cn(
      "flex items-center gap-3 w-full h-8 rounded-lg text-sm transition-colors",
      collapsed ? "justify-center px-0" : "px-2.5",
      accent
        ? "text-foreground font-medium hover:bg-accent"
        : active
          ? "bg-accent text-foreground"
          : "text-foreground/85 hover:bg-accent hover:text-foreground"
    )}
  >
    <span className={cn("flex items-center justify-center", accent && "h-6 w-6 rounded-full bg-primary text-primary-foreground")}>
      {icon}
    </span>
    {!collapsed && <span className="truncate">{label}</span>}
  </button>
);

/**
 * Left navigation in the layout of the Claude app: sections,
 * the chats the user has open (each closable), and the account and Remote
 * Control at the bottom. Collapses to an icon rail. It replaces the tab bar,
 * so it also answers the tab keyboard shortcuts.
 */
export const AppSidebar: React.FC = () => {
  const {
    tabs,
    activeTabId,
    createChatTab,
    createProjectsTab,
    createAgentsTab,
    createUsageTab,
    createMCPTab,
    createClaudeMdTab,
    createSettingsTab,
    activeTab,
    closeTab,
    switchToTab,
  } = useTabState();
  const { status } = useCswapStatus();
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem(COLLAPSED_KEY) === "true");

  useEffect(() => {
    localStorage.setItem(COLLAPSED_KEY, String(collapsed));
    // Fixed-position bars (prompt input, token counter) start at the sidebar's edge
    document.documentElement.style.setProperty("--sidebar-w", collapsed ? "52px" : "256px");
    return () => {
      document.documentElement.style.removeProperty("--sidebar-w");
    };
  }, [collapsed]);

  const openChats = tabs.filter((tab) => !isPageTab(tab));

  // A blank new chat is reused rather than stacking up empty ones
  const newSession = () => {
    const blank = openChats.find((t) => t.type === "chat" && !t.sessionId && !t.sessionData && !t.summary);
    if (blank) switchToTab(blank.id);
    else createChatTab();
  };

  // Tab events from the keyboard shortcuts in App and from other views
  useEffect(() => {
    const onSwitch = (e: Event) => switchToTab((e as CustomEvent).detail.tabId);
    const onNew = newSession;
    const onClose = () => {
      if (activeTabId) closeTab(activeTabId);
    };
    const step = (delta: number) => {
      if (openChats.length === 0) return;
      const i = openChats.findIndex((t) => t.id === activeTabId);
      const next = i < 0 ? 0 : (i + delta + openChats.length) % openChats.length;
      switchToTab(openChats[next].id);
    };
    const onNext = () => step(1);
    const onPrevious = () => step(-1);
    const onIndex = (e: Event) => {
      const tab = openChats[(e as CustomEvent).detail.index];
      if (tab) switchToTab(tab.id);
    };
    const events: [string, (e: Event) => void][] = [
      ["switch-to-tab", onSwitch],
      ["create-chat-tab", onNew],
      ["close-current-tab", onClose],
      ["switch-to-next-tab", onNext],
      ["switch-to-previous-tab", onPrevious],
      ["switch-to-tab-by-index", onIndex],
    ];
    events.forEach(([name, fn]) => window.addEventListener(name, fn));
    return () => events.forEach(([name, fn]) => window.removeEventListener(name, fn));
  }, [openChats, activeTabId, createChatTab, closeTab, switchToTab]);

  const page = activeTab && isPageTab(activeTab) ? activeTab.type : null;

  const active = status?.list.accounts.find((a) => a.active);

  return (
    <aside
      className={cn(
        "h-full flex-shrink-0 flex flex-col border-r border-border bg-card transition-[width] duration-200",
        collapsed ? "w-[52px]" : "w-64"
      )}
    >
      <div className={cn("flex items-center h-11 px-2", collapsed ? "justify-center" : "justify-end")}>
        <button
          onClick={() => setCollapsed((v) => !v)}
          className="h-8 w-8 flex items-center justify-center rounded-lg text-muted-foreground hover:bg-accent hover:text-foreground"
          title={collapsed ? "Open sidebar" : "Close sidebar"}
        >
          {collapsed ? <PanelLeftOpen className="h-4 w-4" /> : <PanelLeftClose className="h-4 w-4" />}
        </button>
      </div>

      <nav className="px-2 space-y-0.5">
        <NavItem icon={<FolderOpen className="h-4 w-4" />} label="Projects" collapsed={collapsed} active={page === "projects"} onClick={() => createProjectsTab()} />
        <NavItem icon={<Bot className="h-4 w-4" />} label="Agents" collapsed={collapsed} active={page === "agents"} onClick={() => createAgentsTab()} />
        <NavItem icon={<BarChart3 className="h-4 w-4" />} label="Usage" collapsed={collapsed} active={page === "usage"} onClick={() => createUsageTab()} />
        <NavItem icon={<Network className="h-4 w-4" />} label="MCP servers" collapsed={collapsed} active={page === "mcp"} onClick={() => createMCPTab()} />
        <NavItem icon={<FileText className="h-4 w-4" />} label="CLAUDE.md" collapsed={collapsed} active={page === "claude-md"} onClick={() => createClaudeMdTab()} />
        <NavItem icon={<SettingsIcon className="h-4 w-4" />} label="Settings" collapsed={collapsed} active={page === "settings"} onClick={() => createSettingsTab()} />
      </nav>

      <div className="flex-1 min-h-0 overflow-y-auto scrollbar-thin mt-4">
        {!collapsed && openChats.length > 0 && (
          <div className="px-2 pb-2">
            <div className="px-2.5 pb-1.5 text-xs font-medium text-muted-foreground">Chats</div>
            {openChats.map((tab) => {
              const isActive = tab.id === activeTabId;
              const label = tabLabel(tab);
              const project = tab.type === "chat" ? projectNameFromPath(tab.initialProjectPath ?? "", "") : "";
              const background = tab.backgroundTasks ?? [];
              return (
                <div
                  key={tab.id}
                  role="button"
                  tabIndex={0}
                  onClick={() => switchToTab(tab.id)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") switchToTab(tab.id);
                  }}
                  onAuxClick={(e) => {
                    if (e.button === 1) closeTab(tab.id);
                  }}
                  title={[label, project, background.length > 0 ? `Running in background: ${background.join(" · ")}` : ""]
                    .filter(Boolean)
                    .join("\n")}
                  className={cn(
                    "group flex items-center gap-2 w-full h-8 pl-2.5 pr-1 rounded-lg text-sm text-left cursor-pointer select-none",
                    isActive ? "bg-accent text-foreground" : "text-foreground/85 hover:bg-accent/70 hover:text-foreground"
                  )}
                >
                  {/* A shell or terminal still running shows as a terminal
                      in place of the spinner, so a chat kept busy only by
                      such a task, even after its reply, says so */}
                  {tab.status === "running" && background.length === 0 && (
                    <Loader2 className="h-3.5 w-3.5 flex-shrink-0 animate-spin text-muted-foreground" />
                  )}
                  {background.length > 0 && (
                    <SquareTerminal
                      className="h-3.5 w-3.5 flex-shrink-0 text-green-500 animate-pulse"
                      aria-label={`${background.length} running in background`}
                    />
                  )}
                  {tab.status === "error" && <AlertCircle className="h-3.5 w-3.5 flex-shrink-0 text-destructive" />}
                  <span className="truncate flex-1">{label}</span>
                  {project && (
                    <span className="flex-shrink-0 max-w-[35%] truncate text-xs text-muted-foreground group-hover:hidden">
                      {project}
                    </span>
                  )}
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      closeTab(tab.id);
                    }}
                    className={cn(
                      "flex-shrink-0 h-6 w-6 items-center justify-center rounded-md text-muted-foreground hover:bg-background/60 hover:text-foreground",
                      isActive ? "flex" : "hidden group-hover:flex"
                    )}
                    title="Close"
                    aria-label={`Close ${label}`}
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <div className={cn("border-t border-border p-2 space-y-1", collapsed && "flex flex-col items-center")}>
        <RemoteControlToggle compact={collapsed} />
        <TelegramIndicator compact={collapsed} />
        {active && (
          <div
            className={cn("flex items-center gap-2.5 rounded-lg h-11", collapsed ? "justify-center w-full" : "px-2")}
            title={`${active.email} · cswap account ${active.number}`}
          >
            <span className="h-7 w-7 flex-shrink-0 rounded-full bg-primary/20 text-primary flex items-center justify-center text-xs font-semibold uppercase">
              {active.email.charAt(0)}
            </span>
            {!collapsed && (
              <div className="min-w-0 leading-tight">
                <div className="text-sm truncate">{active.email}</div>
                <div className="text-xs text-muted-foreground">
                  {active.plan?.label ?? "Account"} · account {active.number}
                </div>
              </div>
            )}
          </div>
        )}
      </div>
    </aside>
  );
};
