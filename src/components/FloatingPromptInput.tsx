import React, { useState, useRef, useEffect } from "react";
import { motion, AnimatePresence } from "framer-motion";
import {
  Send,
  Minimize2,
  Sparkles,
  Zap,
  Square,
  Gauge,
  Check,
  ShieldOff,
  ShieldCheck,
  Pencil,
  ListChecks,
  Plus,
  ArrowUp,
} from "lucide-react";
import { CHAT_COLUMN } from "@/lib/chatLayout";
import { modelDisplayName } from "@/lib/modelName";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Popover } from "@/components/ui/popover";
import { Textarea } from "@/components/ui/textarea";
import { TooltipProvider, TooltipSimple, Tooltip, TooltipTrigger, TooltipContent } from "@/components/ui/tooltip-modern";
import { FilePicker } from "./FilePicker";
import { ImagePreview } from "./ImagePreview";
import { api, type ClaudeModelOption, type FileEntry } from "@/lib/api";
import { isTauriRuntime } from "@/lib/apiAdapter";
import { isAnyElementVisible } from "@/lib/domVisibility";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

/** One line of text: the box is one row tall until the prompt wraps. */
const MIN_TEXTAREA_HEIGHT = 40;

interface FloatingPromptInputProps {
  /**
   * Callback when prompt is sent
   */
  onSend: (prompt: string, model: string, effort?: string, permissionMode?: string) => void;
  /**
   * Whether the input is loading
   */
  isLoading?: boolean;
  /**
   * Whether the input is disabled
   */
  disabled?: boolean;
  /**
   * Default model to select
   */
  defaultModel?: string;
  /**
   * Project path for file picker
   */
  projectPath?: string;
  /**
   * Optional className for styling
   */
  className?: string;
  /**
   * Callback when cancel is clicked (only during loading)
   */
  onCancel?: () => void;
  /**
   * Extra menu items to display in the prompt bar
   */
  extraMenuItems?: React.ReactNode;
  /**
   * Shown in the row under the input, before the model and permission mode
   */
  footerInfo?: React.ReactNode;
  /**
   * Shown first in the row under the input, left of the extra menu items
   */
  footerStart?: React.ReactNode;
  /**
   * Shown directly above the input, in the same column (the prompt queue)
   */
  aboveInput?: React.ReactNode;
  /**
   * The model the chat last ran on, from Claude Code's `system:init`. With
   * "Default" selected no --model is passed, and a resumed chat keeps the
   * model it last used, so the label shows this one.
   */
  sessionModel?: string;
}

export interface FloatingPromptInputRef {
  addImage: (imagePath: string) => void;
  /** Puts the cursor in the prompt box */
  focus: () => void;
  /** Adds text to the end of the prompt, on a new line, for the user to edit and send */
  appendText: (text: string) => void;
}

/**
 * Effort level passed to Claude Code as `--effort`. "auto" passes nothing,
 * so Claude Code uses its own default effort for the model.
 */
type ThinkingMode = string;

/**
 * Effort level configuration
 */
type ThinkingModeConfig = {
  id: ThinkingMode;
  name: string;
  description: string;
  level: number; // 0-5 for visual indicator
  icon: React.ReactNode;
  color: string;
  shortName: string;
};

/** Claude Code's effort levels (`claude --help`: low, medium, high, xhigh, max) */
const EFFORT_INFO: Record<string, Omit<ThinkingModeConfig, "id">> = {
  auto: { name: "Default", description: "Claude Code's default effort for this model", level: 0, icon: <Sparkles className="h-3.5 w-3.5" />, color: "text-muted-foreground", shortName: "D" },
  low: { name: "Low", description: "Fastest, least reasoning", level: 1, icon: <Gauge className="h-3.5 w-3.5" />, color: "text-primary", shortName: "L" },
  medium: { name: "Medium", description: "Balanced speed and reasoning", level: 2, icon: <Gauge className="h-3.5 w-3.5" />, color: "text-primary", shortName: "M" },
  high: { name: "High", description: "More reasoning for harder tasks", level: 3, icon: <Gauge className="h-3.5 w-3.5" />, color: "text-primary", shortName: "H" },
  xhigh: { name: "Extra high", description: "Extended reasoning", level: 4, icon: <Gauge className="h-3.5 w-3.5" />, color: "text-primary", shortName: "XH" },
  max: { name: "Max", description: "Maximum reasoning", level: 5, icon: <Gauge className="h-3.5 w-3.5" />, color: "text-primary", shortName: "Max" },
};

const ALL_EFFORTS = ["low", "medium", "high", "xhigh", "max"];

function effortConfig(id: string): ThinkingModeConfig {
  return { id, ...(EFFORT_INFO[id] ?? { name: id, description: "", level: 3, icon: <Gauge className="h-3.5 w-3.5" />, color: "text-primary", shortName: id }) };
}

/**
 * ThinkingModeIndicator component - Shows visual indicator bars for thinking level
 */
const ThinkingModeIndicator: React.FC<{ level: number; color?: string }> = ({ level, color: _color }) => {
  const getBarColor = (barIndex: number) => {
    if (barIndex > level) return "bg-muted";
    return "bg-primary";
  };
  
  return (
    <div className="flex items-center gap-0.5">
      {[1, 2, 3, 4, 5].map((i) => (
        <div
          key={i}
          className={cn(
            "w-1 h-3 rounded-full transition-all duration-200",
            getBarColor(i),
            i <= level && "shadow-sm"
          )}
        />
      ))}
    </div>
  );
};

/**
 * Claude Code's `--permission-mode` choices that work without approval
 * prompts, which opcode cannot show (`claude --help`, Claude Code 2.1.336).
 */
const PERMISSION_MODES = [
  {
    id: "bypassPermissions",
    name: "Bypass permissions",
    description: "Claude runs every tool without asking.",
    icon: <ShieldOff className="h-3.5 w-3.5" />,
  },
  {
    id: "auto",
    name: "Auto",
    description: "Claude Code's auto mode runs what it judges safe; anything it would ask about is refused.",
    icon: <ShieldCheck className="h-3.5 w-3.5" />,
  },
  {
    id: "acceptEdits",
    name: "Accept edits",
    description: "File edits run; other actions need an allow rule in your settings or are refused.",
    icon: <Pencil className="h-3.5 w-3.5" />,
  },
  {
    id: "plan",
    name: "Plan mode",
    description: "Claude reads and plans but changes nothing.",
    icon: <ListChecks className="h-3.5 w-3.5" />,
  },
];

/** A model's name without Claude Code's "(recommended)"-style note */
function shortModelName(name: string): string {
  return name.replace(/\s*\(.*\)\s*$/, "");
}

/**
 * The label under the prompt. For "Default" it is the model Default runs,
 * as the Claude app shows it: the model the chat last ran on when known,
 * otherwise the one Claude Code names first in that option's description
 * ("Opus 5.5 · Best for everyday, complex tasks").
 */
function modelLabel(model: { name: string; description?: string }, sessionModel?: string): string {
  const short = shortModelName(model.name);
  if (/^default$/i.test(short) && sessionModel) return modelDisplayName(sessionModel);
  if (/^default$/i.test(short) && model.description?.includes(" · ")) {
    return model.description.split(" · ")[0].trim() || short;
  }
  return short;
}

type Model = {
  id: string;
  name: string;
  description: string;
  icon: React.ReactNode;
  shortName: string;
  color: string;
  efforts: string[];
};

function toModel(option: ClaudeModelOption): Model {
  return {
    id: option.value,
    name: option.displayName,
    description: option.description ?? "",
    icon: <Zap className="h-3.5 w-3.5" />,
    shortName: option.value === "default" ? "D" : option.displayName.charAt(0).toUpperCase(),
    color: option.overflow ? "text-muted-foreground" : "text-primary",
    efforts: option.supportsEffort ? option.supportedEffortLevels ?? ALL_EFFORTS : [],
  };
}

/** Shown until Claude Code answers with its own list */
const FALLBACK_MODELS: Model[] = [
  { value: "default", displayName: "Default (recommended)", supportsEffort: true },
  { value: "opus", displayName: "Opus", supportsEffort: true },
  { value: "sonnet", displayName: "Sonnet", supportsEffort: true },
  { value: "haiku", displayName: "Haiku", supportsEffort: true },
].map(toModel);

/** Claude Code's model list, asked once per app run */
let modelsRequest: Promise<Model[]> | null = null;
function loadModels(): Promise<Model[]> {
  if (!modelsRequest) {
    modelsRequest = api
      .getClaudeModels()
      .then((options) => (Array.isArray(options) && options.length ? options.map(toModel) : FALLBACK_MODELS))
      .catch((error) => {
        console.error("Could not read Claude Code's model list:", error);
        modelsRequest = null;
        return FALLBACK_MODELS;
      });
  }
  return modelsRequest;
}

/**
 * FloatingPromptInput component - Fixed position prompt input with model picker
 * 
 * @example
 * const promptRef = useRef<FloatingPromptInputRef>(null);
 * <FloatingPromptInput
 *   ref={promptRef}
 *   onSend={(prompt, model) => console.log('Send:', prompt, model)}
 *   isLoading={false}
 * />
 */
const FloatingPromptInputInner = (
  {
    onSend,
    isLoading = false,
    disabled = false,
    defaultModel = "default",
    projectPath,
    className,
    onCancel,
    extraMenuItems,
    footerInfo,
    footerStart,
    aboveInput,
    sessionModel,
  }: FloatingPromptInputProps,
  ref: React.Ref<FloatingPromptInputRef>,
) => {
  const [prompt, setPrompt] = useState("");
  const [selectedModel, setSelectedModel] = useState<string>(() => localStorage.getItem("opcode.model") || defaultModel);
  const [selectedThinkingMode, setSelectedThinkingMode] = useState<ThinkingMode>(() => localStorage.getItem("opcode.effort") || "auto");
  const [models, setModels] = useState<Model[]>(FALLBACK_MODELS);
  const [permissionMode, setPermissionMode] = useState<string>(() => {
    const saved = localStorage.getItem("opcode.permissionMode");
    return PERMISSION_MODES.some((m) => m.id === saved) ? saved! : "bypassPermissions";
  });
  const [permissionPickerOpen, setPermissionPickerOpen] = useState(false);
  useEffect(() => {
    localStorage.setItem("opcode.permissionMode", permissionMode);
  }, [permissionMode]);
  const selectedPermission = PERMISSION_MODES.find((m) => m.id === permissionMode) ?? PERMISSION_MODES[0];

  useEffect(() => {
    let alive = true;
    loadModels().then((list) => alive && setModels(list));
    return () => {
      alive = false;
    };
  }, []);

  const thinkingModes: ThinkingModeConfig[] = React.useMemo(() => {
    const model = models.find((m) => m.id === selectedModel) || models[0];
    return ["auto", ...(model?.efforts ?? [])].map(effortConfig);
  }, [models, selectedModel]);

  useEffect(() => {
    localStorage.setItem("opcode.model", selectedModel);
    localStorage.setItem("opcode.effort", selectedThinkingMode);
  }, [selectedModel, selectedThinkingMode]);
  const [isExpanded, setIsExpanded] = useState(false);
  const [modelPickerOpen, setModelPickerOpen] = useState(false);
  const [thinkingModePickerOpen, setThinkingModePickerOpen] = useState(false);
  const [showFilePicker, setShowFilePicker] = useState(false);
  const [filePickerQuery, setFilePickerQuery] = useState("");
  const [cursorPosition, setCursorPosition] = useState(0);
  const [embeddedImages, setEmbeddedImages] = useState<string[]>([]);
  const [dragActive, setDragActive] = useState(false);

  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const expandedTextareaRef = useRef<HTMLTextAreaElement>(null);
  const unlistenDragDropRef = useRef<(() => void) | null>(null);
  const [textareaHeight, setTextareaHeight] = useState<number>(MIN_TEXTAREA_HEIGHT);

  /**
   * Sizes the box to its text: 40px (one line) to 240px (about 10 lines). An empty box
   * stays one line; measuring the wrapped placeholder while the layout is
   * still settling at a narrow width would otherwise open it at full height.
   */
  const fitTextarea = (value?: string) => {
    const el = textareaRef.current;
    if (!el || isExpanded) return;
    const text = value ?? el.value;
    if (!text) {
      setTextareaHeight(MIN_TEXTAREA_HEIGHT);
      el.style.height = `${MIN_TEXTAREA_HEIGHT}px`;
      return;
    }
    el.style.height = "auto";
    const newHeight = Math.min(Math.max(el.scrollHeight, MIN_TEXTAREA_HEIGHT), 240);
    setTextareaHeight(newHeight);
    el.style.height = `${newHeight}px`;
  };
  const isIMEComposingRef = useRef(false);

  // Expose a method to add images programmatically
  React.useImperativeHandle(
    ref,
    () => ({
      addImage: (imagePath: string) => {
        setPrompt(currentPrompt => {
          const existingPaths = extractImagePaths(currentPrompt);
          if (existingPaths.includes(imagePath)) {
            return currentPrompt; // Image already added
          }

          // Wrap path in quotes if it contains spaces
          const mention = imagePath.includes(' ') ? `@"${imagePath}"` : `@${imagePath}`;
          const newPrompt = currentPrompt + (currentPrompt.endsWith(' ') || currentPrompt === '' ? '' : ' ') + mention + ' ';

          // Focus the textarea
          setTimeout(() => {
            const target = isExpanded ? expandedTextareaRef.current : textareaRef.current;
            target?.focus();
            target?.setSelectionRange(newPrompt.length, newPrompt.length);
          }, 0);

          return newPrompt;
        });
      },
      appendText: (text: string) => {
        setPrompt((current) => {
          const next = current.trim() ? `${current.replace(/\s+$/, "")}\n\n${text}` : text;
          setTimeout(() => {
            const target = isExpanded ? expandedTextareaRef.current : textareaRef.current;
            target?.focus();
            target?.setSelectionRange(next.length, next.length);
          }, 0);
          return next;
        });
      },
      focus: () => {
        (isExpanded ? expandedTextareaRef.current : textareaRef.current)?.focus();
      }
    }),
    [isExpanded]
  );

  // Helper function to check if a file is an image
  const isImageFile = (path: string): boolean => {
    // Check if it's a data URL
    if (path.startsWith('data:image/')) {
      return true;
    }
    // Otherwise check file extension
    const ext = path.split('.').pop()?.toLowerCase();
    return ['png', 'jpg', 'jpeg', 'gif', 'svg', 'webp', 'ico', 'bmp'].includes(ext || '');
  };

  // Extract image paths from prompt text
  const extractImagePaths = (text: string): string[] => {
    console.log('[extractImagePaths] Input text length:', text.length);
    
    // Updated regex to handle both quoted and unquoted paths
    // Pattern 1: @"path with spaces or data URLs" - quoted paths
    // Pattern 2: @path - unquoted paths (continues until @ or end)
    const quotedRegex = /@"([^"]+)"/g;
    const unquotedRegex = /@([^@\n\s]+)/g;
    
    const pathsSet = new Set<string>(); // Use Set to ensure uniqueness
    
    // First, extract quoted paths (including data URLs)
    let matches = Array.from(text.matchAll(quotedRegex));
    console.log('[extractImagePaths] Quoted matches:', matches.length);
    
    for (const match of matches) {
      const path = match[1]; // No need to trim, quotes preserve exact path
      console.log('[extractImagePaths] Processing quoted path:', path.startsWith('data:') ? 'data URL' : path);
      
      // For data URLs, use as-is; for file paths, convert to absolute
      const fullPath = path.startsWith('data:') 
        ? path 
        : (path.startsWith('/') ? path : (projectPath ? `${projectPath}/${path}` : path));
      
      if (isImageFile(fullPath)) {
        pathsSet.add(fullPath);
      }
    }
    
    // Remove quoted mentions from text to avoid double-matching
    let textWithoutQuoted = text.replace(quotedRegex, '');
    
    // Then extract unquoted paths (typically file paths)
    matches = Array.from(textWithoutQuoted.matchAll(unquotedRegex));
    console.log('[extractImagePaths] Unquoted matches:', matches.length);
    
    for (const match of matches) {
      const path = match[1].trim();
      // Skip if it looks like a data URL fragment (shouldn't happen with proper quoting)
      if (path.includes('data:')) continue;
      
      console.log('[extractImagePaths] Processing unquoted path:', path);
      
      // Convert relative path to absolute if needed
      const fullPath = path.startsWith('/') ? path : (projectPath ? `${projectPath}/${path}` : path);
      
      if (isImageFile(fullPath)) {
        pathsSet.add(fullPath);
      }
    }

    const uniquePaths = Array.from(pathsSet);
    console.log('[extractImagePaths] Final extracted paths (unique):', uniquePaths.length);
    return uniquePaths;
  };

  // Update embedded images when prompt changes
  useEffect(() => {
    console.log('[useEffect] Prompt changed:', prompt);
    const imagePaths = extractImagePaths(prompt);
    console.log('[useEffect] Setting embeddedImages to:', imagePaths);
    setEmbeddedImages(imagePaths);
    
    // Auto-resize on prompt change (handles paste, programmatic changes, etc.)
    fitTextarea();
  }, [prompt, projectPath, isExpanded]);

  // Re-fit when the box changes width (window resize, sidebar open/closed)
  useEffect(() => {
    const el = textareaRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    let lastWidth = el.clientWidth;
    const observer = new ResizeObserver(() => {
      if (el.clientWidth !== lastWidth) {
        lastWidth = el.clientWidth;
        fitTextarea();
      }
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [isExpanded]);

  // Set up Tauri drag-drop event listener
  useEffect(() => {
    // This effect runs only once on component mount to set up the listener.
    let lastDropTime = 0;

    const setupListener = async () => {
      // Native file drag-drop is only available in the desktop app.
      if (!isTauriRuntime()) return;

      try {
        // If a listener from a previous mount/render is still around, clean it up.
        if (unlistenDragDropRef.current) {
          unlistenDragDropRef.current();
        }

        const webview = getCurrentWebviewWindow();
        unlistenDragDropRef.current = await webview.onDragDropEvent((event: any) => {
          // Drag-drop events are window-wide and every chat tab stays mounted
          // (inactive tabs are only hidden), so only the visible prompt reacts.
          if (!isAnyElementVisible([textareaRef.current, expandedTextareaRef.current])) return;

          if (event.payload.type === 'enter' || event.payload.type === 'over') {
            setDragActive(true);
          } else if (event.payload.type === 'leave') {
            setDragActive(false);
          } else if (event.payload.type === 'drop' && event.payload.paths) {
            setDragActive(false);

            const currentTime = Date.now();
            if (currentTime - lastDropTime < 200) {
              // This debounce is crucial to handle the storm of drop events
              // that Tauri/OS can fire for a single user action.
              return;
            }
            lastDropTime = currentTime;

            const droppedPaths = event.payload.paths as string[];
            const imagePaths = droppedPaths.filter(isImageFile);

            if (imagePaths.length > 0) {
              setPrompt(currentPrompt => {
                const existingPaths = extractImagePaths(currentPrompt);
                const newPaths = imagePaths.filter(p => !existingPaths.includes(p));

                if (newPaths.length === 0) {
                  return currentPrompt; // All dropped images are already in the prompt
                }

                // Wrap paths with spaces in quotes for clarity
                const mentionsToAdd = newPaths.map(p => {
                  // If path contains spaces, wrap in quotes
                  if (p.includes(' ')) {
                    return `@"${p}"`;
                  }
                  return `@${p}`;
                }).join(' ');
                const newPrompt = currentPrompt + (currentPrompt.endsWith(' ') || currentPrompt === '' ? '' : ' ') + mentionsToAdd + ' ';

                setTimeout(() => {
                  const target = isExpanded ? expandedTextareaRef.current : textareaRef.current;
                  target?.focus();
                  target?.setSelectionRange(newPrompt.length, newPrompt.length);
                }, 0);

                return newPrompt;
              });
            }
          }
        });
      } catch (error) {
        console.error('Failed to set up Tauri drag-drop listener:', error);
      }
    };

    setupListener();

    return () => {
      // On unmount, ensure we clean up the listener.
      if (unlistenDragDropRef.current) {
        unlistenDragDropRef.current();
        unlistenDragDropRef.current = null;
      }
    };
  }, []); // Empty dependency array ensures this runs only on mount/unmount.

  useEffect(() => {
    // Focus the appropriate textarea when expanded state changes
    if (isExpanded && expandedTextareaRef.current) {
      expandedTextareaRef.current.focus();
    } else if (!isExpanded && textareaRef.current) {
      textareaRef.current.focus();
    }
  }, [isExpanded]);

  const handleTextChange = (e: React.ChangeEvent<HTMLTextAreaElement>) => {
    const newValue = e.target.value;
    const newCursorPosition = e.target.selectionStart || 0;
    
    // Auto-resize textarea based on content
    fitTextarea(newValue);

    // Typing / opens no picker: a slash command is typed out in full and
    // sent to Claude Code as it is, as in the terminal.

    // Check if @ was just typed
    if (projectPath?.trim() && newValue.length > prompt.length && newValue[newCursorPosition - 1] === '@') {
      console.log('[FloatingPromptInput] @ detected, projectPath:', projectPath);
      setShowFilePicker(true);
      setFilePickerQuery("");
      setCursorPosition(newCursorPosition);
    }

    // Check if we're typing after @ (for search query)
    if (showFilePicker && newCursorPosition >= cursorPosition) {
      // Find the @ position before cursor
      let atPosition = -1;
      for (let i = newCursorPosition - 1; i >= 0; i--) {
        if (newValue[i] === '@') {
          atPosition = i;
          break;
        }
        // Stop if we hit whitespace (new word)
        if (newValue[i] === ' ' || newValue[i] === '\n') {
          break;
        }
      }

      if (atPosition !== -1) {
        const query = newValue.substring(atPosition + 1, newCursorPosition);
        setFilePickerQuery(query);
      } else {
        // @ was removed or cursor moved away
        setShowFilePicker(false);
        setFilePickerQuery("");
      }
    }

    setPrompt(newValue);
    setCursorPosition(newCursorPosition);
  };

  const handleFileSelect = (entry: FileEntry) => {
    if (textareaRef.current) {
      // Find the @ position before cursor
      let atPosition = -1;
      for (let i = cursorPosition - 1; i >= 0; i--) {
        if (prompt[i] === '@') {
          atPosition = i;
          break;
        }
        // Stop if we hit whitespace (new word)
        if (prompt[i] === ' ' || prompt[i] === '\n') {
          break;
        }
      }

      if (atPosition === -1) {
        // @ not found, this shouldn't happen but handle gracefully
        console.error('[FloatingPromptInput] @ position not found');
        return;
      }

      // Replace the @ and partial query with the selected path (file or directory)
      const textarea = textareaRef.current;
      const beforeAt = prompt.substring(0, atPosition);
      const afterCursor = prompt.substring(cursorPosition);
      const relativePath = entry.path.startsWith(projectPath || '')
        ? entry.path.slice((projectPath || '').length + 1)
        : entry.path;

      const newPrompt = `${beforeAt}@${relativePath} ${afterCursor}`;
      setPrompt(newPrompt);
      setShowFilePicker(false);
      setFilePickerQuery("");

      // Focus back on textarea and set cursor position after the inserted path
      setTimeout(() => {
        textarea.focus();
        const newCursorPos = beforeAt.length + relativePath.length + 2; // +2 for @ and space
        textarea.setSelectionRange(newCursorPos, newCursorPos);
      }, 0);
    }
  };

  const handleFilePickerClose = () => {
    setShowFilePicker(false);
    setFilePickerQuery("");
    // Return focus to textarea
    setTimeout(() => {
      textareaRef.current?.focus();
    }, 0);
  };


  const handleCompositionStart = () => {
    isIMEComposingRef.current = true;
  };

  const handleCompositionEnd = () => {
    setTimeout(() => {
      isIMEComposingRef.current = false;
    }, 0);
  };

  const isIMEInteraction = (event?: React.KeyboardEvent) => {
    if (isIMEComposingRef.current) {
      return true;
    }

    if (!event) {
      return false;
    }

    const nativeEvent = event.nativeEvent;

    if (nativeEvent.isComposing) {
      return true;
    }

    const key = nativeEvent.key;
    if (key === 'Process' || key === 'Unidentified') {
      return true;
    }

    const keyboardEvent = nativeEvent as unknown as KeyboardEvent;
    const keyCode = keyboardEvent.keyCode ?? (keyboardEvent as unknown as { which?: number }).which;
    if (keyCode === 229) {
      return true;
    }

    return false;
  };

  // The + button: types an @ at the end and opens the file picker for it
  const handleAddFiles = () => {
    const next = prompt + (prompt === "" || /\s$/.test(prompt) ? "@" : " @");
    setPrompt(next);
    setCursorPosition(next.length);
    setShowFilePicker(true);
    setFilePickerQuery("");
    setTimeout(() => {
      textareaRef.current?.focus();
      textareaRef.current?.setSelectionRange(next.length, next.length);
    }, 0);
  };

  const handleSend = () => {
    if (isIMEInteraction()) {
      return;
    }

    if (prompt.trim() && !disabled) {
      const finalPrompt = prompt.trim();

      const effort = thinkingModes.some((m) => m.id === selectedThinkingMode) && selectedThinkingMode !== "auto"
        ? selectedThinkingMode
        : undefined;
      onSend(finalPrompt, selectedModel, effort, permissionMode);
      setPrompt("");
      setEmbeddedImages([]);
      setTextareaHeight(MIN_TEXTAREA_HEIGHT); // Reset height after sending
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    // Esc stops the running reply, as in Claude Code (pickers take Esc first)
    if (e.key === 'Escape' && isLoading && !showFilePicker) {
      e.preventDefault();
      onCancel?.();
      return;
    }

    if (showFilePicker && e.key === 'Escape') {
      e.preventDefault();
      setShowFilePicker(false);
      setFilePickerQuery("");
      return;
    }

    // Add keyboard shortcut for expanding
    if (e.key === 'e' && (e.ctrlKey || e.metaKey) && e.shiftKey) {
      e.preventDefault();
      setIsExpanded(true);
      return;
    }

    if (
      e.key === "Enter" &&
      !e.shiftKey &&
      !isExpanded &&
      !showFilePicker
    ) {
      if (isIMEInteraction(e)) {
        return;
      }
      e.preventDefault();
      handleSend();
    }
  };

  const handlePaste = async (e: React.ClipboardEvent) => {
    const items = e.clipboardData?.items;
    if (!items) return;

    for (const item of items) {
      if (item.type.startsWith('image/')) {
        e.preventDefault();
        
        // Get the image blob
        const blob = item.getAsFile();
        if (!blob) continue;

        try {
          // Convert blob to base64
          const reader = new FileReader();
          reader.onload = () => {
            const base64Data = reader.result as string;
            
            // Add the base64 data URL directly to the prompt
            setPrompt(currentPrompt => {
              // Use the data URL directly as the image reference
              const mention = `@"${base64Data}"`;
              const newPrompt = currentPrompt + (currentPrompt.endsWith(' ') || currentPrompt === '' ? '' : ' ') + mention + ' ';
              
              // Focus the textarea and move cursor to end
              setTimeout(() => {
                const target = isExpanded ? expandedTextareaRef.current : textareaRef.current;
                target?.focus();
                target?.setSelectionRange(newPrompt.length, newPrompt.length);
              }, 0);

              return newPrompt;
            });
          };
          
          reader.readAsDataURL(blob);
        } catch (error) {
          console.error('Failed to paste image:', error);
        }
      }
    }
  };

  // Browser drag and drop handlers - just prevent default behavior
  // Actual file handling is done via Tauri's window-level drag-drop events
  const handleDrag = (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    // Visual feedback is handled by Tauri events
  };

  const handleDrop = (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    // File processing is handled by Tauri's onDragDropEvent
  };

  const handleRemoveImage = (index: number) => {
    // Remove the corresponding @mention from the prompt
    const imagePath = embeddedImages[index];
    
    // For data URLs, we need to handle them specially since they're always quoted
    if (imagePath.startsWith('data:')) {
      // Simply remove the exact quoted data URL
      const quotedPath = `@"${imagePath}"`;
      const newPrompt = prompt.replace(quotedPath, '').trim();
      setPrompt(newPrompt);
      return;
    }
    
    // For file paths, use the original logic
    const escapedPath = imagePath.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const escapedRelativePath = imagePath.replace(projectPath + '/', '').replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    
    // Create patterns for both quoted and unquoted mentions
    const patterns = [
      // Quoted full path
      new RegExp(`@"${escapedPath}"\\s?`, 'g'),
      // Unquoted full path
      new RegExp(`@${escapedPath}\\s?`, 'g'),
      // Quoted relative path
      new RegExp(`@"${escapedRelativePath}"\\s?`, 'g'),
      // Unquoted relative path
      new RegExp(`@${escapedRelativePath}\\s?`, 'g')
    ];

    let newPrompt = prompt;
    for (const pattern of patterns) {
      newPrompt = newPrompt.replace(pattern, '');
    }

    setPrompt(newPrompt.trim());
  };

  const selectedModelData = models.find(m => m.id === selectedModel) || models[0];
  const selectedEffort = thinkingModes.find((m) => m.id === selectedThinkingMode);

  return (
    <TooltipProvider>
    <>
      {/* Expanded Modal */}
      <AnimatePresence>
        {isExpanded && (
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-background/80 backdrop-blur-sm"
            onClick={() => setIsExpanded(false)}
          >
            <motion.div
              initial={{ opacity: 0, y: 8 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -8 }}
              transition={{ duration: 0.15 }}
              className="bg-background border border-border rounded-lg shadow-lg w-full max-w-2xl p-4 space-y-4"
              onClick={(e) => e.stopPropagation()}
            >
              <div className="flex items-center justify-between">
                <h3 className="text-sm font-medium">Compose your prompt</h3>
                <TooltipSimple content="Minimize" side="bottom">
                  <motion.div
                    whileTap={{ scale: 0.97 }}
                    transition={{ duration: 0.15 }}
                  >
                    <Button
                      variant="ghost"
                      size="icon"
                      onClick={() => setIsExpanded(false)}
                      className="h-8 w-8"
                    >
                      <Minimize2 className="h-4 w-4" />
                    </Button>
                  </motion.div>
                </TooltipSimple>
              </div>

              {/* Image previews in expanded mode */}
              {embeddedImages.length > 0 && (
                <ImagePreview
                  images={embeddedImages}
                  onRemove={handleRemoveImage}
                  className="border-t border-border pt-2"
                />
              )}

              <Textarea
                ref={expandedTextareaRef}
                value={prompt}
                onChange={handleTextChange}
                onCompositionStart={handleCompositionStart}
                onCompositionEnd={handleCompositionEnd}
                onPaste={handlePaste}
                placeholder="Type your message..."
                className="min-h-[200px] resize-none"
                disabled={disabled}
                onDragEnter={handleDrag}
                onDragLeave={handleDrag}
                onDragOver={handleDrag}
                onDrop={handleDrop}
              />

              <div className="flex items-center justify-between">
                <div className="flex items-center gap-4">
                  <div className="flex items-center gap-2">
                    <span className="text-xs text-muted-foreground">Model:</span>
                    <Popover
                      trigger={
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => setModelPickerOpen(!modelPickerOpen)}
                          className="gap-2"
                        >
                          <span className={selectedModelData.color}>
                            {selectedModelData.icon}
                          </span>
                          {selectedModelData.name}
                        </Button>
                      }
                      content={
                        <div className="w-[300px] p-1">
                          {models.map((model) => (
                            <button
                              key={model.id}
                              onClick={() => {
                                setSelectedModel(model.id);
                                setModelPickerOpen(false);
                              }}
                              className={cn(
                                "w-full flex items-start gap-3 p-3 rounded-md transition-colors text-left",
                                "hover:bg-accent",
                                selectedModel === model.id && "bg-accent"
                              )}
                            >
                              <div className="mt-0.5">
                                <span className={model.color}>
                                  {model.icon}
                                </span>
                              </div>
                              <div className="flex-1 space-y-1">
                                <div className="font-medium text-sm">{model.name}</div>
                                <div className="text-xs text-muted-foreground">
                                  {model.description}
                                </div>
                              </div>
                            </button>
                          ))}
                        </div>
                      }
                      open={modelPickerOpen}
                      onOpenChange={setModelPickerOpen}
                      align="start"
                      side="top"
                    />
                  </div>

                  <div className="flex items-center gap-2">
                    <span className="text-xs text-muted-foreground">Effort:</span>
                    <Popover
                      trigger={
                        <Tooltip>
                          <TooltipTrigger asChild>
                            <Button
                              variant="outline"
                                size="sm"
                                onClick={() => setThinkingModePickerOpen(!thinkingModePickerOpen)}
                                className="gap-2"
                              >
                                <span className={thinkingModes.find(m => m.id === selectedThinkingMode)?.color}>
                                  {thinkingModes.find(m => m.id === selectedThinkingMode)?.icon}
                                </span>
                                <ThinkingModeIndicator 
                                  level={thinkingModes.find(m => m.id === selectedThinkingMode)?.level || 0} 
                                />
                              </Button>
                            </TooltipTrigger>
                            <TooltipContent>
                              <p className="font-medium">{thinkingModes.find(m => m.id === selectedThinkingMode)?.name || "Auto"}</p>
                              <p className="text-xs text-muted-foreground">{thinkingModes.find(m => m.id === selectedThinkingMode)?.description}</p>
                            </TooltipContent>
                          </Tooltip>
                      }
                      content={
                        <div className="w-[280px] p-1">
                          {thinkingModes.map((mode) => (
                            <button
                              key={mode.id}
                              onClick={() => {
                                setSelectedThinkingMode(mode.id);
                                setThinkingModePickerOpen(false);
                              }}
                              className={cn(
                                "w-full flex items-start gap-3 p-3 rounded-md transition-colors text-left",
                                "hover:bg-accent",
                                selectedThinkingMode === mode.id && "bg-accent"
                              )}
                            >
                              <span className={cn("mt-0.5", mode.color)}>
                                {mode.icon}
                              </span>
                              <div className="flex-1 space-y-1">
                                <div className="font-medium text-sm">
                                  {mode.name}
                                </div>
                                <div className="text-xs text-muted-foreground">
                                  {mode.description}
                                </div>
                              </div>
                              <ThinkingModeIndicator level={mode.level} />
                            </button>
                          ))}
                        </div>
                      }
                      open={thinkingModePickerOpen}
                      onOpenChange={setThinkingModePickerOpen}
                      align="start"
                      side="top"
                    />
                  </div>
                </div>

                <TooltipSimple content="Send message" side="top">
                  <motion.div
                    whileTap={{ scale: 0.97 }}
                    transition={{ duration: 0.15 }}
                  >
                    <Button
                      onClick={handleSend}
                      disabled={!prompt.trim() || disabled}
                      size="default"
                      className="min-w-[60px]"
                    >
                      {isLoading ? (
                        <div className="rotating-symbol text-primary-foreground" />
                      ) : (
                        <Send className="h-4 w-4" />
                      )}
                    </Button>
                  </motion.div>
                </TooltipSimple>
              </div>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Fixed Position Input Bar */}
      <div
        className={cn(
          "fixed bottom-7 left-[var(--sidebar-w,0px)] right-0 z-40 bg-background px-4",
          dragActive && "ring-2 ring-primary ring-offset-2",
          className
        )}
        onDragEnter={handleDrag}
        onDragLeave={handleDrag}
        onDragOver={handleDrag}
        onDrop={handleDrop}
      >
        {/* Messages fade out above the prompt instead of being cut off */}
        <div className="pointer-events-none absolute inset-x-0 -top-8 h-8 bg-gradient-to-t from-background to-transparent" />
        <div className={cn(CHAT_COLUMN, "mx-auto")}>
          {aboveInput}

          {/* Image previews */}
          {embeddedImages.length > 0 && (
            <ImagePreview
              images={embeddedImages}
              onRemove={handleRemoveImage}
              className="border-b border-border"
            />
          )}

          <div className="pt-2 pb-2">
            {/* The prompt in one rounded box, as in the Claude app: add files on
                the left, send on the right once there is something to send */}
            <div
              className={cn(
                "relative flex items-end gap-1 rounded-xl border border-input bg-card pl-1.5 pr-1.5 transition-colors focus-within:border-ring",
                dragActive && "border-primary"
              )}
            >
              <TooltipSimple content="Add files (@)" side="top">
                <Button
                  variant="ghost"
                  size="icon"
                  onClick={handleAddFiles}
                  disabled={disabled || !projectPath?.trim()}
                  className="h-7 w-7 mb-[6px] flex-shrink-0 text-muted-foreground hover:text-foreground hover:bg-accent/60"
                  aria-label="Add files"
                >
                  <Plus className="h-4 w-4" />
                </Button>
              </TooltipSimple>

              <Textarea
                ref={textareaRef}
                value={prompt}
                onChange={handleTextChange}
                onKeyDown={handleKeyDown}
                onCompositionStart={handleCompositionStart}
                onCompositionEnd={handleCompositionEnd}
                onPaste={handlePaste}
                placeholder={dragActive ? "Drop images here..." : disabled && !projectPath ? "Choose a folder below to start this chat" : "Type / for commands, @ for files"}
                disabled={disabled}
                rows={1}
                className={cn(
                  "flex-1 min-h-0 resize-none border-0 bg-transparent shadow-none px-1.5 py-[9px] text-sm leading-[22px] focus-visible:ring-0 focus-visible:ring-offset-0",
                  textareaHeight >= 240 && "overflow-y-auto scrollbar-thin"
                )}
                style={{
                  height: `${textareaHeight}px`,
                  overflowY: textareaHeight >= 240 ? 'auto' : 'hidden'
                }}
              />

              {(isLoading || prompt.trim()) && (
                <TooltipSimple content={isLoading ? "Stop generation" : "Send message (Enter)"} side="top">
                  <Button
                    onClick={isLoading ? onCancel : handleSend}
                    disabled={isLoading ? false : (!prompt.trim() || disabled)}
                    variant={isLoading ? "secondary" : "default"}
                    size="icon"
                    className="h-7 w-7 mb-[6px] flex-shrink-0 rounded-lg"
                    aria-label={isLoading ? "Stop" : "Send"}
                  >
                    {isLoading ? <Square className="h-3.5 w-3.5" /> : <ArrowUp className="h-4 w-4" />}
                  </Button>
                </TooltipSimple>
              )}

                {/* File Picker */}
                <AnimatePresence>
                  {showFilePicker && projectPath && projectPath.trim() && (
                    <FilePicker
                      basePath={projectPath.trim()}
                      onSelect={handleFileSelect}
                      onClose={handleFilePickerClose}
                      initialQuery={filePickerQuery}
                    />
                  )}
                </AnimatePresence>

            </div>

            {/* Under the box, right-aligned with it: model, effort and permission mode */}
            <div className="flex items-center justify-between gap-2 h-7 mt-1 text-xs text-muted-foreground">
              <div className="flex items-center gap-0.5 min-w-0">
                {footerStart}
                <div className="flex items-center gap-0.5 [&_button]:h-6 [&_button]:w-6">
                  {extraMenuItems}
                </div>
              </div>
              <div className="flex items-center gap-1">
                {footerInfo}
                <Popover
                  trigger={
                    <button
                      type="button"
                      disabled={disabled}
                      title={selectedModelData.description}
                      className="h-6 px-1.5 rounded-md flex items-center gap-1.5 hover:bg-accent/60 hover:text-foreground disabled:opacity-50"
                    >
                      <span className="text-foreground/90">{modelLabel(selectedModelData, sessionModel)}</span>
                      {selectedEffort && selectedEffort.id !== "auto" && <span>{selectedEffort.name}</span>}
                    </button>
                  }
                      content={
                        <div className="w-[300px] p-1">
                          <div className="px-3 pt-1.5 pb-1 text-xs text-muted-foreground">Model</div>
                          <div className="max-h-[min(50vh,360px)] overflow-y-auto scrollbar-thin">
                          {models.map((model) => (
                            <button
                              key={model.id}
                              onClick={() => setSelectedModel(model.id)}
                              className={cn(
                                "w-full flex items-start gap-3 px-3 py-2 rounded-md text-left hover:bg-accent",
                                selectedModel === model.id && "bg-accent"
                              )}
                            >
                              <div className="flex-1 space-y-0.5">
                                <div className="text-sm">{model.name}</div>
                                {model.description && (
                                  <div className="text-xs text-muted-foreground">{model.description}</div>
                                )}
                              </div>
                              {selectedModel === model.id && <Check className="h-4 w-4 mt-0.5" />}
                            </button>
                          ))}
                          </div>
                          {thinkingModes.length > 1 && (
                            <>
                              <div className="my-1 border-t border-border" />
                              <div className="px-3 pt-1 pb-1.5 text-xs text-muted-foreground">Effort</div>
                              <div className="flex flex-wrap gap-1 px-2 pb-2">
                                {thinkingModes.map((mode) => (
                                  <button
                                    key={mode.id}
                                    title={mode.description}
                                    onClick={() => setSelectedThinkingMode(mode.id)}
                                    className={cn(
                                      "h-7 px-2.5 rounded-md text-xs border",
                                      selectedThinkingMode === mode.id
                                        ? "border-primary text-foreground bg-primary/10"
                                        : "border-border text-muted-foreground hover:bg-accent hover:text-foreground"
                                    )}
                                  >
                                    {mode.name}
                                  </button>
                                ))}
                              </div>
                            </>
                          )}
                        </div>
                      }
                  open={modelPickerOpen}
                  onOpenChange={setModelPickerOpen}
                  align="end"
                  side="top"
                />
                <Popover
                  trigger={
                    <button
                      type="button"
                      disabled={disabled}
                      title={selectedPermission.description}
                      className={cn(
                        "h-6 px-1.5 rounded-md hover:bg-accent/60 disabled:opacity-50",
                        permissionMode === "bypassPermissions" ? "text-foreground/90" : "hover:text-foreground"
                      )}
                    >
                      {selectedPermission.name}
                    </button>
                  }
                    content={
                      <div className="w-[300px] p-1">
                        {PERMISSION_MODES.map((mode) => (
                          <button
                            key={mode.id}
                            onClick={() => {
                              setPermissionMode(mode.id);
                              setPermissionPickerOpen(false);
                            }}
                            className={cn(
                              "w-full flex items-start gap-3 px-3 py-2 rounded-md text-left hover:bg-accent",
                              permissionMode === mode.id && "bg-accent"
                            )}
                          >
                            <span className="mt-0.5 text-muted-foreground">{mode.icon}</span>
                            <div className="flex-1 space-y-0.5">
                              <div className="text-sm">{mode.name}</div>
                              <div className="text-xs text-muted-foreground">{mode.description}</div>
                            </div>
                            {permissionMode === mode.id && <Check className="h-4 w-4 mt-0.5" />}
                          </button>
                        ))}
                      </div>
                    }
                  open={permissionPickerOpen}
                  onOpenChange={setPermissionPickerOpen}
                  align="end"
                  side="top"
                />
              </div>
            </div>
          </div>
        </div>
      </div>
    </>
    </TooltipProvider>
  );
};

export const FloatingPromptInput = React.forwardRef<
  FloatingPromptInputRef,
  FloatingPromptInputProps
>(FloatingPromptInputInner);

FloatingPromptInput.displayName = 'FloatingPromptInput';
