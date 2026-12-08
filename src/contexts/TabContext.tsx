import React, { createContext, useState, useContext, useCallback, useEffect, useRef } from 'react';
import { TabPersistenceService } from '@/services/tabPersistence';
import { SessionPersistenceService } from '@/services/sessionPersistence';
import { api } from '@/lib/api';
import { buildProjectPathIndex, projectIdForPath, projectNameFromPath, resolveRestoredProjectPath } from '@/lib/projectPaths';

export interface Tab {
  id: string;
  type: 'chat' | 'agent' | 'agents' | 'projects' | 'usage' | 'mcp' | 'settings' | 'claude-md' | 'claude-file' | 'agent-execution' | 'create-agent' | 'import-agent';
  title: string;
  summary?: string; // for chat tabs - the session's first prompt, shown in the sidebar
  sessionId?: string;  // for chat tabs
  sessionData?: any; // for chat tabs - stores full session object
  agentRunId?: string; // for agent tabs
  agentData?: any; // for agent-execution tabs
  claudeFileId?: string; // for claude-file tabs
  initialProjectPath?: string; // for chat tabs
  clearedAt?: number; // for chat tabs - when /clear last emptied it
  projectPath?: string; // for agent-execution tabs
  status: 'active' | 'idle' | 'running' | 'complete' | 'error';
  backgroundTasks?: string[]; // for chat tabs - what its Claude Code runs in the background now; not saved
  hasUnsavedChanges: boolean;
  order: number;
  icon?: string;
  createdAt: Date;
  updatedAt: Date;
}

const PAGE_TYPES: ReadonlySet<Tab['type']> = new Set<Tab['type']>([
  'projects', 'agents', 'usage', 'mcp', 'settings', 'claude-md', 'claude-file', 'create-agent', 'import-agent',
]);

/**
 * A page (Projects, Settings, Usage...) rather than a chat or agent run. The
 * window shows at most one page tab; the sidebar lists only the other tabs.
 */
export function isPageTab(tab: Pick<Tab, 'type'>): boolean {
  return PAGE_TYPES.has(tab.type);
}

interface TabContextType {
  tabs: Tab[];
  activeTabId: string | null;
  /** Adds a tab and, unless `activate` is false, brings it to the front. */
  addTab: (tab: Omit<Tab, 'id' | 'order' | 'createdAt' | 'updatedAt'>, activate?: boolean) => string;
  removeTab: (id: string) => void;
  updateTab: (id: string, updates: Partial<Tab>) => void;
  setActiveTab: (id: string) => void;
  reorderTabs: (startIndex: number, endIndex: number) => void;
  getTabById: (id: string) => Tab | undefined;
  closeAllTabs: () => void;
  getTabsByType: (type: 'chat' | 'agent') => Tab[];
}

const TabContext = createContext<TabContextType | undefined>(undefined);

// const STORAGE_KEY = 'opcode_tabs'; // No longer needed - persistence disabled
const MAX_TABS = 20;

export const TabProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [activeTabId, setActiveTabId] = useState<string | null>(null);
  const isInitialized = useRef(false);
  // Set once the saved tabs are in state: saving before then would overwrite
  // them with the empty list the provider starts with.
  const isLoaded = useRef(false);
  const saveTimeoutRef = useRef<NodeJS.Timeout>();

  // Load tabs from storage on mount
  useEffect(() => {
    const loadTabs = async () => {
    if (isInitialized.current) return;
    isInitialized.current = true;

    // Migrate from old format if needed
    TabPersistenceService.migrateFromOldFormat();

    // Try to load saved tabs
    const { tabs: savedTabs, activeTabId: savedActiveTabId } = TabPersistenceService.loadTabs();
    
    if (savedTabs.length > 0) {
      // Persisted project paths may be stale (older builds could save a wrongly
      // reconstructed path). Re-resolve them from the backend, but only when
      // there is a chat tab to restore, and with a single listing call.
      let currentPaths: ReadonlyMap<string, string> = new Map();
      if (savedTabs.some((tab) => tab.type === 'chat' && tab.sessionId)) {
        try {
          currentPaths = buildProjectPathIndex(await api.listProjects());
        } catch (error) {
          console.warn('Could not refresh project paths, using saved ones:', error);
        }
      }

      // For chat tabs, restore session data
      const restoredTabs = await Promise.all(savedTabs.map(async (tab) => {
        if (tab.type === 'chat' && tab.sessionId) {
          // Check if session can be restored. A chat started in opcode has
          // no saved record until its history has been loaded once, so find
          // its project from the tab's path instead: without one the chat
          // would open empty.
          let storedData = SessionPersistenceService.loadSession(tab.sessionId);
          // The folder holding the session's file wins over a saved record or
          // the tab's path, which can name another chat's project.
          const located = await api.locateSession(tab.sessionId).catch(() => null);
          if (located && located.projectPath && storedData?.projectId !== located.projectId) {
            storedData = {
              ...(storedData ?? { sessionId: tab.sessionId, timestamp: Date.now() }),
              projectId: located.projectId,
              projectPath: located.projectPath,
            };
            SessionPersistenceService.saveSession(
              storedData.sessionId,
              storedData.projectId,
              storedData.projectPath,
              storedData.lastMessageCount,
              storedData.scrollPosition
            );
          }
          const projectId = storedData ? undefined : projectIdForPath(tab.initialProjectPath, currentPaths);
          if (!storedData && projectId) {
            storedData = {
              sessionId: tab.sessionId,
              projectId,
              projectPath: currentPaths.get(projectId)!,
              timestamp: Date.now(),
            };
          }
          if (storedData) {
            const projectPath = resolveRestoredProjectPath(
              storedData.projectPath,
              storedData.projectId,
              currentPaths
            );
            const sessionData = { ...storedData, projectPath };
            if (projectPath !== storedData.projectPath) {
              // Repair the saved record so the stale path is not reused next time
              SessionPersistenceService.saveSession(
                storedData.sessionId,
                storedData.projectId,
                projectPath,
                storedData.lastMessageCount,
                storedData.scrollPosition
              );
            }
            // Create a Session object for the tab
            const session = SessionPersistenceService.createSessionFromRestoreData(sessionData);
            return {
              ...tab,
              sessionData: session,
              initialProjectPath: sessionData.projectPath
            };
          }
        }
        return tab;
      }));
      
      // Tabs saved by builds that named a tab after its whole Windows path
      // (`C:\Users\me\repo`) get the folder name instead.
      const namedTabs = restoredTabs.map((tab) =>
        tab.type === 'chat' && /[\\/]/.test(tab.title)
          ? { ...tab, title: projectNameFromPath(tab.initialProjectPath || tab.title, tab.title) }
          : tab
      );
      // Builds that gave each page its own tab may have saved several; keep the
      // chats and only the page that was in front.
      const keptTabs = namedTabs
        .filter((tab) => !isPageTab(tab) || tab.id === savedActiveTabId)
        .map((tab, index) => ({ ...tab, order: index }));
      setTabs(keptTabs);
      setActiveTabId(
        keptTabs.some((tab) => tab.id === savedActiveTabId) ? savedActiveTabId : keptTabs[0]?.id ?? null
      );
    }
    // With nothing saved the window opens on the welcome screen: no tab is
    // created until the user opens a chat or a page.
    isLoaded.current = true;
    };
    
    loadTabs();
  }, []);

  // Save tabs to localStorage with debounce
  useEffect(() => {
    // Don't save until the saved tabs are loaded
    if (!isLoaded.current) return;
    
    // Clear existing timeout
    if (saveTimeoutRef.current) {
      clearTimeout(saveTimeoutRef.current);
    }

    // Debounce saving to avoid excessive writes
    saveTimeoutRef.current = setTimeout(() => {
      TabPersistenceService.saveTabs(tabs, activeTabId);
    }, 500); // Wait 500ms after last change before saving

    return () => {
      if (saveTimeoutRef.current) {
        clearTimeout(saveTimeoutRef.current);
      }
    };
  }, [tabs, activeTabId]);

  // Save tabs immediately when window is about to close
  useEffect(() => {
    const handleBeforeUnload = () => {
      if (isLoaded.current) {
        TabPersistenceService.saveTabs(tabs, activeTabId);
      }
    };

    window.addEventListener('beforeunload', handleBeforeUnload);
    
    return () => {
      window.removeEventListener('beforeunload', handleBeforeUnload);
      // Save one final time when component unmounts
      if (isLoaded.current) {
        TabPersistenceService.saveTabs(tabs, activeTabId);
      }
    };
  }, [tabs, activeTabId]);

  const generateTabId = () => {
    return `tab-${Date.now()}-${Math.random().toString(36).substr(2, 9)}`;
  };

  const addTab = useCallback((tabData: Omit<Tab, 'id' | 'order' | 'createdAt' | 'updatedAt'>, activate = true): string => {
    if (tabs.length >= MAX_TABS) {
      throw new Error(`Maximum number of tabs (${MAX_TABS}) reached`);
    }

    const newTab: Tab = {
      ...tabData,
      id: generateTabId(),
      order: tabs.length,
      createdAt: new Date(),
      updatedAt: new Date()
    };

    setTabs(prevTabs => [...prevTabs, newTab]);
    if (activate) setActiveTabId(newTab.id);
    return newTab.id;
  }, [tabs.length]);

  const removeTab = useCallback((id: string) => {
    setTabs(prevTabs => {
      const filteredTabs = prevTabs.filter(tab => tab.id !== id);
      
      // Reorder remaining tabs
      const reorderedTabs = filteredTabs.map((tab, index) => ({
        ...tab,
        order: index
      }));

      // Update active tab if necessary
      if (activeTabId === id && reorderedTabs.length > 0) {
        const removedTabIndex = prevTabs.findIndex(tab => tab.id === id);
        const newActiveIndex = Math.min(removedTabIndex, reorderedTabs.length - 1);
        setActiveTabId(reorderedTabs[newActiveIndex].id);
      } else if (reorderedTabs.length === 0) {
        setActiveTabId(null);
      }

      return reorderedTabs;
    });
  }, [activeTabId]);

  const updateTab = useCallback((id: string, updates: Partial<Tab>) => {
    setTabs(prevTabs => 
      prevTabs.map(tab => 
        tab.id === id 
          ? { ...tab, ...updates, updatedAt: new Date() }
          : tab
      )
    );
  }, []);

  const setActiveTab = useCallback((id: string) => {
    if (tabs.find(tab => tab.id === id)) {
      setActiveTabId(id);
    }
  }, [tabs]);

  const reorderTabs = useCallback((startIndex: number, endIndex: number) => {
    setTabs(prevTabs => {
      const newTabs = [...prevTabs];
      const [removed] = newTabs.splice(startIndex, 1);
      newTabs.splice(endIndex, 0, removed);
      
      // Update order property
      return newTabs.map((tab, index) => ({
        ...tab,
        order: index
      }));
    });
  }, []);

  const getTabById = useCallback((id: string): Tab | undefined => {
    return tabs.find(tab => tab.id === id);
  }, [tabs]);

  const closeAllTabs = useCallback(() => {
    setTabs([]);
    setActiveTabId(null);
    TabPersistenceService.clearTabs();
  }, []);

  const getTabsByType = useCallback((type: 'chat' | 'agent'): Tab[] => {
    return tabs.filter(tab => tab.type === type);
  }, [tabs]);

  const value: TabContextType = {
    tabs,
    activeTabId,
    addTab,
    removeTab,
    updateTab,
    setActiveTab,
    reorderTabs,
    getTabById,
    closeAllTabs,
    getTabsByType
  };

  return (
    <TabContext.Provider value={value}>
      {children}
    </TabContext.Provider>
  );
};

export const useTabContext = () => {
  const context = useContext(TabContext);
  if (!context) {
    throw new Error('useTabContext must be used within a TabProvider');
  }
  return context;
};
