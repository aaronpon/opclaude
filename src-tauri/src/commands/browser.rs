//! Browser control: whether chat processes start with Claude in Chrome.
//!
//! With it on, every chat process gets `--chrome`, so Claude can use the
//! user's Chrome through the Claude in Chrome extension; with it off, it gets
//! `--no-chrome`. Claude Code 2.1.336 connects the `claude-in-chrome` MCP
//! server under `--chrome` in `-p --input-format stream-json` mode (its
//! `mcp_status` control request lists it as connected) and leaves it out
//! under `--no-chrome`. Remote Control servers get `CLAUDE_CODE_ENABLE_CFC=1`
//! instead (see `remote_control.rs`). The setting is kept in `browser.json` in
//! the app data folder and is on unless the user turned it off.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager};

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct BrowserConfig {
    #[serde(default = "default_true")]
    enabled: bool,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl BrowserConfig {
    fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(&tmp, path)
    }
}

pub struct BrowserState {
    path: PathBuf,
    enabled: AtomicBool,
}

impl BrowserState {
    pub fn new(path: PathBuf) -> Self {
        let enabled = BrowserConfig::load(&path).enabled;
        Self { path, enabled: AtomicBool::new(enabled) }
    }
}

/// Whether chat processes start with Claude in Chrome.
pub fn enabled(app: &AppHandle) -> bool {
    app.try_state::<BrowserState>().map_or(false, |s| s.enabled.load(Ordering::Relaxed))
}

/// The Claude Code flag for the setting.
pub fn chrome_flag(on: bool) -> &'static str {
    if on {
        "--chrome"
    } else {
        "--no-chrome"
    }
}

#[tauri::command]
pub fn browser_control_status(state: tauri::State<'_, BrowserState>) -> bool {
    state.enabled.load(Ordering::Relaxed)
}

/// Turns browser control on or off. It applies to the next chat process; a
/// running one is replaced at its next prompt (see `run_session`).
#[tauri::command]
pub fn browser_set_enabled(state: tauri::State<'_, BrowserState>, enabled: bool) -> Result<bool, String> {
    BrowserConfig { enabled }
        .save(&state.path)
        .map_err(|e| format!("Could not save the browser control setting: {}", e))?;
    state.enabled.store(enabled, Ordering::Relaxed);
    Ok(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("opcode-browser-test-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("browser.json")
    }

    #[test]
    fn on_when_never_set_or_unreadable() {
        let path = temp_path("missing");
        assert!(BrowserConfig::load(&path).enabled);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json").unwrap();
        assert!(BrowserConfig::load(&path).enabled);
        std::fs::write(&path, "{}").unwrap();
        assert!(BrowserConfig::load(&path).enabled);
    }

    #[test]
    fn turning_it_off_is_kept() {
        let path = temp_path("saved");
        BrowserConfig { enabled: false }.save(&path).unwrap();
        assert_eq!(BrowserConfig::load(&path), BrowserConfig { enabled: false });
        assert!(!BrowserState::new(path).enabled.load(Ordering::Relaxed));
    }

    #[test]
    fn flag_follows_the_setting() {
        assert_eq!(chrome_flag(true), "--chrome");
        assert_eq!(chrome_flag(false), "--no-chrome");
    }
}
