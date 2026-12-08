/**
 * Links open in the default browser, as in the Claude app. A plain link
 * would otherwise load the site into opcode's own window, replacing the app
 * with no way back to the chat.
 */

/** Schemes handed to the default browser or mail app. */
const EXTERNAL_SCHEMES = new Set(["http:", "https:", "mailto:"]);

/**
 * The URL to open outside opcode for a link's `href`, or null for links that
 * stay inside the app (in-page anchors, the app's own pages) or that nothing
 * should open (`javascript:`, `file:` and other schemes).
 *
 * @param href - The link's `href` attribute
 * @param appOrigin - The app's own origin, such as `http://tauri.localhost`
 */
export function externalUrl(href: string | null | undefined, appOrigin: string): string | null {
  if (!href) return null;
  const trimmed = href.trim();
  if (!trimmed || trimmed.startsWith("#")) return null;
  let url: URL;
  try {
    url = new URL(trimmed, appOrigin);
  } catch {
    return null;
  }
  if (!EXTERNAL_SCHEMES.has(url.protocol)) return null;
  if (url.origin === appOrigin) return null;
  return url.href;
}

/**
 * Sends every web link clicked in the window to the default browser instead
 * of navigating opcode's window; other links (file paths, `javascript:`) do
 * nothing. Covers left, middle and modifier clicks.
 * Returns a function that removes the handler.
 */
export function installExternalLinkHandler(open: (url: string) => unknown): () => void {
  const handle = (event: MouseEvent) => {
    if (event.defaultPrevented) return;
    if (event.type === "auxclick" && event.button !== 1) return;
    const target = event.target as Element | null;
    const anchor = target?.closest?.("a[href]") as HTMLAnchorElement | null;
    if (!anchor) return;
    const href = anchor.getAttribute("href")?.trim() ?? "";
    if (href.startsWith("#")) return;
    // Nothing else navigates opcode's window: it has no pages of its own to
    // link to, and a file path in a reply (`src/app.ts`) would load a blank
    // page in its place.
    event.preventDefault();
    const url = externalUrl(href, window.location.origin);
    if (!url) return;
    Promise.resolve(open(url)).catch((error) => console.error("Could not open link:", error));
  };
  document.addEventListener("click", handle, true);
  document.addEventListener("auxclick", handle, true);
  return () => {
    document.removeEventListener("click", handle, true);
    document.removeEventListener("auxclick", handle, true);
  };
}
