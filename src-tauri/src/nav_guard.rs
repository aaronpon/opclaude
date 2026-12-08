//! Keeps opcode's window on opcode. The frontend sends clicked links to the
//! default browser (src/lib/externalLinks.ts); this catches every other way a
//! web page could load into the window in the app's place (a link it missed,
//! `window.location`, a form, a redirect), which left the user on the site
//! with no way back to the chat. Such a navigation is cancelled and its URL
//! goes to the default browser.

use tauri::{plugin::TauriPlugin, Runtime, Url};

/// What to do with a navigation of an opcode webview.
#[derive(Debug, PartialEq, Eq)]
pub enum Navigation {
    /// The app's own page, or a blank or inline document: let it load.
    Allow,
    /// A web or mail link: cancel it and open it in the default browser.
    OpenOutside,
    /// Anything else (`file:`, `javascript:`, custom schemes): cancel it.
    Block,
}

/// Decides a navigation to `url`. The app is served from `tauri://localhost`
/// or `http(s)://tauri.localhost` (Windows); a debug build also allows
/// `localhost`, where `tauri dev` serves the frontend.
pub fn decide(url: &Url) -> Navigation {
    match url.scheme() {
        "tauri" | "about" | "data" | "blob" => Navigation::Allow,
        "http" | "https" => {
            let host = url.host_str().unwrap_or("");
            if host == "tauri.localhost" || (cfg!(debug_assertions) && host == "localhost") {
                Navigation::Allow
            } else {
                Navigation::OpenOutside
            }
        }
        "mailto" => Navigation::OpenOutside,
        _ => Navigation::Block,
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new("nav-guard")
        .on_navigation(|webview, url| match decide(url) {
            Navigation::Allow => true,
            Navigation::OpenOutside => {
                #[allow(deprecated)]
                {
                    use tauri::Manager;
                    use tauri_plugin_shell::ShellExt;
                    if let Err(e) = webview.app_handle().shell().open(url.as_str(), None) {
                        log::warn!("Could not open a link in the browser: {}", e);
                    }
                }
                false
            }
            Navigation::Block => false,
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decide_str(url: &str) -> Navigation {
        decide(&Url::parse(url).unwrap())
    }

    #[test]
    fn the_app_itself_loads() {
        assert_eq!(decide_str("http://tauri.localhost/"), Navigation::Allow);
        assert_eq!(decide_str("https://tauri.localhost/index.html#/chat"), Navigation::Allow);
        assert_eq!(decide_str("tauri://localhost/"), Navigation::Allow);
        assert_eq!(decide_str("about:blank"), Navigation::Allow);
    }

    #[test]
    fn web_and_mail_links_go_to_the_browser() {
        assert_eq!(decide_str("https://docs.claude.com/en/docs"), Navigation::OpenOutside);
        assert_eq!(decide_str("http://example.com"), Navigation::OpenOutside);
        assert_eq!(decide_str("mailto:someone@example.com"), Navigation::OpenOutside);
        // A look-alike host is not the app
        assert_eq!(decide_str("https://tauri.localhost.example.com/"), Navigation::OpenOutside);
    }

    #[test]
    fn other_schemes_go_nowhere() {
        assert_eq!(decide_str("file:///C:/Users/me/notes.txt"), Navigation::Block);
        assert_eq!(decide_str("javascript:alert(1)"), Navigation::Block);
    }
}
