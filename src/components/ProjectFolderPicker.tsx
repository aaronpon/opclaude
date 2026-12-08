import React, { useEffect, useState } from "react";
import { Check, ChevronDown, Folder, FolderOpen } from "lucide-react";
import { Popover } from "@/components/ui/popover";
import { api, type Project } from "@/lib/api";
import { projectNameFromPath, recentProjects } from "@/lib/projectPaths";
import { cn } from "@/lib/utils";

interface ProjectFolderPickerProps {
  /** The chat's folder, empty while none is chosen */
  projectPath: string;
  /** Called with the folder picked */
  onChange: (path: string) => void;
  /** Once the chat has started its folder is fixed: the button only shows it */
  locked?: boolean;
}

/**
 * The folder button in the row under the prompt box. A new chat starts with
 * no folder; this offers the recently used projects and the system folder
 * dialog.
 */
export const ProjectFolderPicker: React.FC<ProjectFolderPickerProps> = ({ projectPath, onChange, locked }) => {
  const [open, setOpen] = useState(false);
  const [projects, setProjects] = useState<Project[]>([]);

  useEffect(() => {
    if (!open) return;
    api.listProjects().then((list) => setProjects(recentProjects(list, 8))).catch(() => setProjects([]));
  }, [open]);

  const pick = (path: string) => {
    setOpen(false);
    if (path) onChange(path);
  };

  const chooseFolder = async () => {
    setOpen(false);
    try {
      const { open: openDialog } = await import("@tauri-apps/plugin-dialog");
      const selected = await openDialog({ directory: true, multiple: false, title: "Choose a folder for this chat" });
      if (typeof selected === "string" && selected) onChange(selected);
    } catch (err) {
      console.error("Folder dialog failed:", err);
    }
  };

  const label = projectPath ? projectNameFromPath(projectPath) : "Choose folder";
  const button = (
    <button
      type="button"
      disabled={locked}
      title={projectPath || "Choose the folder this chat works in"}
      className={cn(
        "h-6 px-1.5 rounded-md flex items-center gap-1.5 max-w-[220px]",
        locked ? "cursor-default" : "hover:bg-accent/60 hover:text-foreground",
        !projectPath && "text-primary"
      )}
    >
      <Folder className="h-3.5 w-3.5 flex-shrink-0" />
      <span className="truncate">{label}</span>
      {!locked && <ChevronDown className="h-3 w-3 flex-shrink-0" />}
    </button>
  );

  if (locked) return button;

  return (
    <Popover
      trigger={button}
      content={
        <div className="w-[320px] p-1">
          <div className="px-3 pt-1.5 pb-1 text-xs text-muted-foreground">Recent projects</div>
          <div className="max-h-[min(50vh,320px)] overflow-y-auto scrollbar-thin">
            {projects.length === 0 && <div className="px-3 py-2 text-xs text-muted-foreground">None yet</div>}
            {projects.map((p) => (
              <button
                key={p.id}
                onClick={() => pick(p.path)}
                title={p.path}
                className={cn(
                  "w-full flex items-center gap-3 px-3 py-1.5 rounded-md text-left hover:bg-accent",
                  p.path === projectPath && "bg-accent"
                )}
              >
                <div className="flex-1 min-w-0">
                  <div className="text-sm truncate">{projectNameFromPath(p.path)}</div>
                  <div className="text-xs text-muted-foreground truncate">{p.path}</div>
                </div>
                {p.path === projectPath && <Check className="h-4 w-4 flex-shrink-0" />}
              </button>
            ))}
          </div>
          <div className="my-1 border-t border-border" />
          <button
            onClick={chooseFolder}
            className="w-full flex items-center gap-3 px-3 py-2 rounded-md text-left text-sm hover:bg-accent"
          >
            <FolderOpen className="h-4 w-4" />
            Choose folder…
          </button>
        </div>
      }
      open={open}
      onOpenChange={setOpen}
      align="start"
      side="top"
    />
  );
};
