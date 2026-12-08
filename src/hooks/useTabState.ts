import { useCallback, useMemo } from 'react';
import { Tab, isPageTab, useTabContext } from '@/contexts/TabContext';
import type { Session } from '@/lib/api';
import { chatSummary } from '@/lib/chatTitle';
import { projectNameFromPath } from '@/lib/projectPaths';

interface UseTabStateReturn {
  // State
  tabs: Tab[];
  activeTab: Tab | undefined;
  activeTabId: string | null;
  tabCount: number;
  chatTabCount: number;
  agentTabCount: number;
  
  // Operations
  createChatTab: (projectId?: string, title?: string, projectPath?: string) => string;
  /** Lists a chat for an existing session in the sidebar without switching to it. */
  addBackgroundChatTab: (session: Session) => string;
  createAgentTab: (agentRunId: string, agentName: string) => string;
  createAgentExecutionTab: (agent: any, tabId: string, projectPath?: string) => string;
  createProjectsTab: () => string | null;
  createAgentsTab: () => string | null;
  createUsageTab: () => string | null;
  createMCPTab: () => string | null;
  createSettingsTab: () => string | null;
  createClaudeMdTab: () => string | null;
  createClaudeFileTab: (fileId: string, fileName: string) => string;
  createCreateAgentTab: () => string;
  createImportAgentTab: () => string;
  closeTab: (id: string, force?: boolean) => Promise<boolean>;
  closeCurrentTab: () => Promise<boolean>;
  switchToTab: (id: string) => void;
  switchToNextTab: () => void;
  switchToPreviousTab: () => void;
  switchToTabByIndex: (index: number) => void;
  updateTab: (id: string, updates: Partial<Tab>) => void;
  updateTabTitle: (id: string, title: string) => void;
  updateTabStatus: (id: string, status: Tab['status']) => void;
  markTabAsChanged: (id: string, hasChanges: boolean) => void;
  findTabBySessionId: (sessionId: string) => Tab | undefined;
  findTabByAgentRunId: (agentRunId: string) => Tab | undefined;
  findTabByType: (type: Tab['type']) => Tab | undefined;
  canAddTab: () => boolean;
}

export const useTabState = (): UseTabStateReturn => {
  const {
    tabs,
    activeTabId,
    addTab,
    removeTab,
    updateTab,
    setActiveTab,
    getTabById,
    getTabsByType
  } = useTabContext();

  const activeTab = useMemo(() => 
    activeTabId ? getTabById(activeTabId) : undefined,
    [activeTabId, getTabById]
  );

  const tabCount = tabs.length;
  const chatTabCount = useMemo(() => getTabsByType('chat').length, [getTabsByType]);
  const agentTabCount = useMemo(() => getTabsByType('agent').length, [getTabsByType]);

  const createChatTab = useCallback((projectId?: string, title?: string, projectPath?: string): string => {
    const tabTitle = title || `Chat ${chatTabCount + 1}`;
    return addTab({
      type: 'chat',
      title: tabTitle,
      sessionId: projectId,
      initialProjectPath: projectPath,
      status: 'idle',
      hasUnsavedChanges: false,
      icon: 'message-square'
    });
  }, [addTab, chatTabCount]);

  const addBackgroundChatTab = useCallback((session: Session): string => {
    return addTab({
      type: 'chat',
      title: projectNameFromPath(session.project_path, 'Session'),
      summary: chatSummary(session.first_message),
      sessionId: session.id,
      sessionData: session,
      initialProjectPath: session.project_path,
      status: 'idle',
      hasUnsavedChanges: false,
      icon: 'message-square'
    }, false);
  }, [addTab]);

  const createAgentTab = useCallback((agentRunId: string, agentName: string): string => {
    // Check if tab already exists
    const existingTab = tabs.find(tab => tab.agentRunId === agentRunId);
    if (existingTab) {
      setActiveTab(existingTab.id);
      return existingTab.id;
    }

    return addTab({
      type: 'agent',
      title: agentName,
      agentRunId,
      status: 'running',
      hasUnsavedChanges: false,
      icon: 'bot'
    });
  }, [addTab, tabs, setActiveTab]);

  // Pages (Projects, Settings, Usage and the rest) share one tab, the way the
  // Claude app swaps its main view: opening a page replaces the page shown
  // before it instead of adding a tab. Chats are the only tabs that pile up.
  const openPage = useCallback((page: Omit<Tab, 'id' | 'order' | 'createdAt' | 'updatedAt' | 'status' | 'hasUnsavedChanges'>): string => {
    const pageTab = tabs.find(tab => isPageTab(tab));
    if (pageTab) {
      updateTab(pageTab.id, {
        ...page,
        claudeFileId: page.claudeFileId,
        status: 'idle',
        hasUnsavedChanges: false,
      });
      setActiveTab(pageTab.id);
      return pageTab.id;
    }
    return addTab({ ...page, status: 'idle', hasUnsavedChanges: false });
  }, [addTab, tabs, setActiveTab, updateTab]);

  const createProjectsTab = useCallback(
    (): string | null => openPage({ type: 'projects', title: 'Projects', icon: 'folder' }),
    [openPage]
  );

  const createAgentsTab = useCallback(
    (): string | null => openPage({ type: 'agents', title: 'Agents', icon: 'bot' }),
    [openPage]
  );

  const createUsageTab = useCallback(
    (): string | null => openPage({ type: 'usage', title: 'Usage', icon: 'bar-chart' }),
    [openPage]
  );

  const createMCPTab = useCallback(
    (): string | null => openPage({ type: 'mcp', title: 'MCP Servers', icon: 'server' }),
    [openPage]
  );

  const createSettingsTab = useCallback(
    (): string | null => openPage({ type: 'settings', title: 'Settings', icon: 'settings' }),
    [openPage]
  );

  const createClaudeMdTab = useCallback(
    (): string | null => openPage({ type: 'claude-md', title: 'CLAUDE.md', icon: 'file-text' }),
    [openPage]
  );

  const createClaudeFileTab = useCallback(
    (fileId: string, fileName: string): string =>
      openPage({ type: 'claude-file', title: fileName, claudeFileId: fileId, icon: 'file-text' }),
    [openPage]
  );

  const createAgentExecutionTab = useCallback((agent: any, _tabId: string, projectPath?: string): string => {
    return addTab({
      type: 'agent-execution',
      title: `Run: ${agent.name}`,
      agentData: agent,
      projectPath: projectPath,
      status: 'idle',
      hasUnsavedChanges: false,
      icon: 'bot'
    });
  }, [addTab]);

  const createCreateAgentTab = useCallback(
    (): string => openPage({ type: 'create-agent', title: 'Create Agent', icon: 'plus' }),
    [openPage]
  );

  const createImportAgentTab = useCallback(
    (): string => openPage({ type: 'import-agent', title: 'Import Agent', icon: 'import' }),
    [openPage]
  );

  const closeTab = useCallback(async (id: string, force: boolean = false): Promise<boolean> => {
    const tab = getTabById(id);
    if (!tab) return true;

    // Check for unsaved changes
    if (!force && tab.hasUnsavedChanges) {
      // In a real implementation, you'd show a confirmation dialog here
      const confirmed = window.confirm(`Tab "${tab.title}" has unsaved changes. Close anyway?`);
      if (!confirmed) return false;
    }

    removeTab(id);
    return true;
  }, [getTabById, removeTab]);

  const closeCurrentTab = useCallback(async (): Promise<boolean> => {
    if (!activeTabId) return true;
    return closeTab(activeTabId);
  }, [activeTabId, closeTab]);

  const switchToNextTab = useCallback(() => {
    if (tabs.length === 0) return;
    
    const currentIndex = tabs.findIndex(tab => tab.id === activeTabId);
    const nextIndex = (currentIndex + 1) % tabs.length;
    setActiveTab(tabs[nextIndex].id);
  }, [tabs, activeTabId, setActiveTab]);

  const switchToPreviousTab = useCallback(() => {
    if (tabs.length === 0) return;
    
    const currentIndex = tabs.findIndex(tab => tab.id === activeTabId);
    const previousIndex = currentIndex === 0 ? tabs.length - 1 : currentIndex - 1;
    setActiveTab(tabs[previousIndex].id);
  }, [tabs, activeTabId, setActiveTab]);

  const switchToTabByIndex = useCallback((index: number) => {
    if (index >= 0 && index < tabs.length) {
      setActiveTab(tabs[index].id);
    }
  }, [tabs, setActiveTab]);

  const updateTabTitle = useCallback((id: string, title: string) => {
    updateTab(id, { title });
  }, [updateTab]);

  const updateTabStatus = useCallback((id: string, status: Tab['status']) => {
    updateTab(id, { status });
  }, [updateTab]);

  const markTabAsChanged = useCallback((id: string, hasChanges: boolean) => {
    updateTab(id, { hasUnsavedChanges: hasChanges });
  }, [updateTab]);

  const findTabBySessionId = useCallback((sessionId: string): Tab | undefined => {
    return tabs.find(tab => tab.type === 'chat' && tab.sessionId === sessionId);
  }, [tabs]);

  const findTabByAgentRunId = useCallback((agentRunId: string): Tab | undefined => {
    return tabs.find(tab => tab.type === 'agent' && tab.agentRunId === agentRunId);
  }, [tabs]);

  const findTabByType = useCallback((type: Tab['type']): Tab | undefined => {
    return tabs.find(tab => tab.type === type);
  }, [tabs]);

  const canAddTab = useCallback((): boolean => {
    return tabs.length < 20; // MAX_TABS from context
  }, [tabs.length]);

  return {
    // State
    tabs,
    activeTab,
    activeTabId,
    tabCount,
    chatTabCount,
    agentTabCount,
    
    // Operations
    createChatTab,
    addBackgroundChatTab,
    createAgentTab,
    createAgentExecutionTab,
    createProjectsTab,
    createAgentsTab,
    createUsageTab,
    createMCPTab,
    createSettingsTab,
    createClaudeMdTab,
    createClaudeFileTab,
    createCreateAgentTab,
    createImportAgentTab,
    closeTab,
    closeCurrentTab,
    switchToTab: setActiveTab,
    switchToNextTab,
    switchToPreviousTab,
    switchToTabByIndex,
    updateTab,
    updateTabTitle,
    updateTabStatus,
    markTabAsChanged,
    findTabBySessionId,
    findTabByAgentRunId,
    findTabByType,
    canAddTab
  };
};