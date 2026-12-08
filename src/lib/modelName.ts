/**
 * Display name for a model id as Claude Code reports it in `system:init`
 * ("claude-haiku-5-5" → "Haiku 5.5", "claude-opus-5-5[1m]" → "Opus 5.5").
 * An id in another shape is returned unchanged.
 */
export function modelDisplayName(id: string): string {
  const m = /^claude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?:-\d{8})?(?:\[.*\])?$/i.exec(id.trim());
  if (!m) return id;
  const family = m[1].charAt(0).toUpperCase() + m[1].slice(1).toLowerCase();
  return m[3] ? `${family} ${m[2]}.${m[3]}` : `${family} ${m[2]}`;
}
