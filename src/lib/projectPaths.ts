/**
 * Helpers for keeping persisted project paths in sync with what the backend
 * currently reports.
 *
 * Older builds could persist a wrongly reconstructed path (for example
 * `/home/michal/mikes/p` for `/home/michal_mikes/p`). The project id (the
 * folder name under `~/.claude/projects`) is stable, so on restore the path is
 * re-resolved from the backend's current project list instead of trusting
 * what is in localStorage.
 */

/** Minimal shape of a project needed to build the lookup index. */
export interface ProjectPathSource {
  id: string;
  path: string;
}

/**
 * Builds a project id -> current path lookup from the backend project list.
 * Projects with an empty path are skipped so they can never overwrite a
 * stored value.
 *
 * @param projects - Projects as returned by `api.listProjects()`
 */
export function buildProjectPathIndex(
  projects: ReadonlyArray<ProjectPathSource>
): Map<string, string> {
  const index = new Map<string, string>();
  for (const project of projects) {
    if (project.id && project.path) {
      index.set(project.id, project.path);
    }
  }
  return index;
}

/**
 * The `count` projects used most recently (latest session, else when the
 * project folder was created), newest first, skipping projects with no path.
 */
export function recentProjects<T extends ProjectPathSource & { created_at: number; most_recent_session?: number }>(
  projects: ReadonlyArray<T>,
  count: number
): T[] {
  const lastUsed = (p: T) => p.most_recent_session ?? p.created_at;
  return projects
    .filter((p) => p.path)
    .slice()
    .sort((a, b) => lastUsed(b) - lastUsed(a))
    .slice(0, count);
}

/**
 * The id of the project whose path is `path`, from an index built by
 * {@link buildProjectPathIndex}. Slash direction, a trailing slash and (as
 * Windows paths are case-insensitive) letter case are ignored.
 *
 * @param path - Project path, such as a chat tab's `initialProjectPath`
 * @param currentPaths - Index from {@link buildProjectPathIndex}
 */
export function projectIdForPath(
  path: string | null | undefined,
  currentPaths: ReadonlyMap<string, string>
): string | undefined {
  const normalize = (p: string) => p.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
  if (!path) return undefined;
  const wanted = normalize(path);
  for (const [id, projectPath] of currentPaths) {
    if (normalize(projectPath) === wanted) return id;
  }
  return undefined;
}

/**
 * Returns the path to use for a restored session: the backend's current path
 * for the project when known, otherwise the stored one.
 *
 * @param storedPath - Path saved in localStorage
 * @param projectId - Project id (folder name) the session belongs to
 * @param currentPaths - Index from {@link buildProjectPathIndex}
 */
export function resolveRestoredProjectPath(
  storedPath: string,
  projectId: string,
  currentPaths: ReadonlyMap<string, string>
): string {
  return currentPaths.get(projectId) ?? storedPath;
}

/**
 * Last folder of a project path, for tab titles and headers. Splits on both
 * `/` and `\` so Windows paths (`C:\Users\me\repo`) give `repo`, not the
 * whole path.
 *
 * @param path - Absolute project path from the backend
 * @param fallback - Returned when the path has no folder name
 */
export function projectNameFromPath(path: string | null | undefined, fallback = 'Project'): string {
  if (!path) return fallback;
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts[parts.length - 1] || fallback;
}
