//! claude-swap auto-switch run by opcode itself, so no separate `cswap auto`
//! window is needed.
//!
//! opcode keeps one `cswap auto --json` process running while auto-switch is
//! on, restarts it if it exits, and stops it when opcode closes. cswap does
//! the deciding and the switching; opcode only reads the JSON events it
//! prints (claude-swap docs/json-output.md: one object per line, additive
//! fields, unknown kinds ignored).
//!
//! The switch percentages and strategy are cswap's own settings
//! (`cswap config set autoswitch.threshold ...`), so the command line and
//! opcode share them. cswap reads them when `cswap auto` starts, so changing
//! one restarts the process. Whether opcode runs the loop at all is opcode's
//! setting, kept in `autoswitch.json` in the app data folder.
//!
//! Two `cswap auto` loops on one machine would each switch on their own
//! (cswap has no guard against it), so opcode does not start its loop while
//! another one is running; the status names that process and the Settings
//! page offers to stop it and run the loop here instead.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

/// Events kept for the status (newest last).
const RECENT_EVENTS: usize = 20;
/// Wait before starting `cswap auto` again after it exits on its own.
const RESTART_DELAY: Duration = Duration::from_secs(30);
/// How long a scan for other `cswap auto` processes is reused.
const EXTERNAL_SCAN_TTL: Duration = Duration::from_secs(15);

fn default_true() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for AutoSwitchConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl AutoSwitchConfig {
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
        std::fs::rename(tmp, path)
    }
}

#[derive(Default)]
struct Inner {
    /// Bumped on every start and stop; a loop whose number is no longer
    /// current exits instead of restarting.
    generation: u64,
    pid: Option<u32>,
    started_at: Option<String>,
    recent: VecDeque<serde_json::Value>,
    last_error: Option<String>,
    external: Vec<u32>,
    external_scanned: Option<Instant>,
}

pub struct AutoSwitchState {
    config_path: PathBuf,
    config: Mutex<AutoSwitchConfig>,
    inner: Arc<Mutex<Inner>>,
}

impl AutoSwitchState {
    pub fn new(config_path: PathBuf) -> Self {
        let config = AutoSwitchConfig::load(&config_path);
        Self {
            config_path,
            config: Mutex::new(config),
            inner: Arc::new(Mutex::new(Inner::default())),
        }
    }

    fn enabled(&self) -> bool {
        self.config.lock().map(|c| c.enabled).unwrap_or(true)
    }
}

/// Whether a command line is a `cswap auto` loop (not `--once`, which exits
/// by itself). The first argument after the executable that is not a flag
/// must be `auto`.
pub(crate) fn is_auto_loop(command_line: &str) -> bool {
    let mut words = split_command_line(command_line);
    let basename = |w: &str| w.rsplit(['/', '\\']).next().unwrap_or(w).to_ascii_lowercase();
    // `ps` shows a script's interpreter first: `python3 /path/cswap auto`
    if words.first().map(|w| basename(w).starts_with("python")).unwrap_or(false) {
        words.remove(0);
        while words.first().map(|w| w.starts_with('-')).unwrap_or(false) {
            words.remove(0);
        }
    }
    if !words.first().map(|w| basename(w).starts_with("cswap")).unwrap_or(false) {
        return false;
    }
    let mut rest = words.iter().skip(1).filter(|w| !w.starts_with('-'));
    if rest.next().map(String::as_str) != Some("auto") {
        return false;
    }
    !words.iter().any(|w| w == "--once" || w == "--dry-run" || w == "-h" || w == "--help")
}

/// Splits a command line at spaces outside double quotes, dropping quotes.
fn split_command_line(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Reads `pid<TAB>command line` rows and keeps the `cswap auto` loops other
/// than `own`.
pub(crate) fn auto_loops_in(listing: &str, own: Option<u32>) -> Vec<u32> {
    listing
        .lines()
        .filter_map(|row| {
            let (pid, cmd) = row.trim().split_once(char::is_whitespace)?;
            let pid: u32 = pid.trim().parse().ok()?;
            (Some(pid) != own && is_auto_loop(cmd.trim())).then_some(pid)
        })
        .collect()
}

fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Processes running `cswap auto` that opcode did not start.
async fn scan_external(own: Option<u32>) -> Vec<u32> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("powershell");
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_Process -Filter \"Name='cswap.exe'\" | ForEach-Object { \"$($_.ProcessId)`t$($_.CommandLine)\" }",
        ]);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("ps");
        c.args(["-eo", "pid=,args="]);
        c
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    hide_window(&mut cmd);
    match tokio::time::timeout(Duration::from_secs(15), cmd.output()).await {
        Ok(Ok(out)) => auto_loops_in(&String::from_utf8_lossy(&out.stdout), own),
        _ => Vec::new(),
    }
}

fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut kill = std::process::Command::new("taskkill");
        kill.args(["/T", "/F", "/PID", &pid.to_string()]);
        use std::os::windows::process::CommandExt;
        kill.creation_flags(0x0800_0000);
        let _ = kill.status();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill").arg(pid.to_string()).status();
    }
}

/// A one-line description of an event for the status, or None for events
/// that change nothing worth showing.
pub(crate) fn event_error(event: &serde_json::Value) -> Option<String> {
    (event.get("event")?.as_str()? == "error")
        .then(|| event.get("message").and_then(|m| m.as_str()).unwrap_or("error").to_string())
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Runs `cswap auto --json` until the loop's generation is replaced,
/// starting it again after `RESTART_DELAY` whenever it exits.
async fn run_loop(app: AppHandle, inner: Arc<Mutex<Inner>>, generation: u64) {
    let current = |inner: &Arc<Mutex<Inner>>| inner.lock().map(|g| g.generation == generation).unwrap_or(false);
    while current(&inner) {
        let mut cmd = Command::new("cswap");
        cmd.args(["auto", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        hide_window(&mut cmd);
        match cmd.spawn() {
            Err(e) => {
                if let Ok(mut g) = inner.lock() {
                    g.last_error = Some(format!("cswap could not be started: {}", e));
                }
            }
            Ok(mut child) => {
                if let Ok(mut g) = inner.lock() {
                    if g.generation != generation {
                        let _ = child.start_kill();
                        return;
                    }
                    g.pid = child.id();
                    g.started_at = Some(now_iso());
                    g.last_error = None;
                }
                // The last line cswap wrote to stderr, for when it exits
                let stderr_tail = Arc::new(Mutex::new(String::new()));
                if let Some(stderr) = child.stderr.take() {
                    let tail = stderr_tail.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(stderr).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            if !line.trim().is_empty() {
                                if let Ok(mut t) = tail.lock() {
                                    *t = line.chars().take(300).collect();
                                }
                            }
                        }
                    });
                }
                if let Some(stdout) = child.stdout.take() {
                    let mut lines = BufReader::new(stdout).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                        let kind = event.get("event").and_then(|k| k.as_str()).unwrap_or("").to_string();
                        if let Ok(mut g) = inner.lock() {
                            if kind != "sleep" {
                                g.recent.push_back(event.clone());
                                while g.recent.len() > RECENT_EVENTS {
                                    g.recent.pop_front();
                                }
                            }
                            if let Some(message) = event_error(&event) {
                                g.last_error = Some(message);
                            } else if kind == "poll" {
                                g.last_error = None;
                            }
                        }
                        if kind == "switch" {
                            super::cswap::note_account_switch();
                            let _ = app.emit("autoswitch-switched", &event);
                        }
                    }
                }
                let status = child.wait().await;
                if let Ok(mut g) = inner.lock() {
                    g.pid = None;
                    if g.generation != generation {
                        return;
                    }
                    let tail = stderr_tail.lock().map(|t| t.clone()).unwrap_or_default();
                    let code = status.map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
                    g.last_error = Some(if tail.is_empty() {
                        format!("cswap auto stopped ({}); starting it again", code)
                    } else {
                        format!("cswap auto stopped ({}): {}", code, tail)
                    });
                }
            }
        }
        tokio::time::sleep(RESTART_DELAY).await;
    }
}

fn stop_loop(state: &AutoSwitchState) {
    let pid = state.inner.lock().ok().and_then(|mut g| {
        g.generation += 1;
        g.started_at = None;
        g.pid.take()
    });
    if let Some(pid) = pid {
        kill_tree(pid);
    }
}

fn start_loop(app: &AppHandle, state: &AutoSwitchState) {
    stop_loop(state);
    let generation = state.inner.lock().map(|g| g.generation).unwrap_or(0);
    tauri::async_runtime::spawn(run_loop(app.clone(), state.inner.clone(), generation));
}

async fn external_loops(state: &AutoSwitchState, fresh: bool) -> Vec<u32> {
    let (own, cached) = {
        let g = state.inner.lock().unwrap();
        let valid = !fresh && g.external_scanned.map(|t| t.elapsed() < EXTERNAL_SCAN_TTL).unwrap_or(false);
        (g.pid, valid.then(|| g.external.clone()))
    };
    if let Some(list) = cached {
        return list;
    }
    let list = scan_external(own).await;
    if let Ok(mut g) = state.inner.lock() {
        g.external = list.clone();
        g.external_scanned = Some(Instant::now());
    }
    list
}

/// Starts the loop at launch when auto-switch is on and no other
/// `cswap auto` is running.
pub fn start_on_launch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AutoSwitchState>();
        if !state.enabled() {
            return;
        }
        if external_loops(&state, true).await.is_empty() {
            start_loop(&app, &state);
        }
    });
}

pub fn stop_on_exit(state: &AutoSwitchState) {
    stop_loop(state);
}

async fn status_json(state: &AutoSwitchState) -> serde_json::Value {
    let external = external_loops(state, false).await;
    let enabled = state.enabled();
    let g = state.inner.lock().unwrap();
    serde_json::json!({
        "enabled": enabled,
        "running": g.pid.is_some(),
        "pid": g.pid,
        "startedAt": g.started_at,
        "externalPids": external,
        "lastError": g.last_error,
        "recent": g.recent.iter().cloned().collect::<Vec<_>>(),
    })
}

#[tauri::command]
pub async fn autoswitch_status(state: tauri::State<'_, AutoSwitchState>) -> Result<serde_json::Value, String> {
    Ok(status_json(&state).await)
}

/// Turns opcode's auto-switch on or off. Turning it on while another
/// `cswap auto` runs fails with that process named, unless `take_over`
/// is set, which stops that process first.
#[tauri::command]
pub async fn autoswitch_set_enabled(
    app: AppHandle,
    state: tauri::State<'_, AutoSwitchState>,
    enabled: bool,
    take_over: Option<bool>,
) -> Result<serde_json::Value, String> {
    {
        let mut config = state.config.lock().map_err(|e| e.to_string())?;
        config.enabled = enabled;
        config.save(&state.config_path).map_err(|e| format!("Could not save the setting: {}", e))?;
    }
    if !enabled {
        stop_loop(&state);
        return Ok(status_json(&state).await);
    }
    let external = external_loops(&state, true).await;
    if !external.is_empty() {
        if !take_over.unwrap_or(false) {
            return Ok(status_json(&state).await);
        }
        for pid in &external {
            kill_tree(*pid);
        }
        if let Ok(mut g) = state.inner.lock() {
            g.external.clear();
            g.external_scanned = None;
        }
    }
    start_loop(&app, &state);
    Ok(status_json(&state).await)
}

/// Runs a cswap command that changes something; an error carries what cswap
/// printed to stderr.
async fn run_cswap_checked(args: &[&str]) -> Result<(), String> {
    let mut cmd = Command::new("cswap");
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    hide_window(&mut cmd);
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| "cswap did not answer within 30 seconds".to_string())?
        .map_err(|e| format!("cswap is not installed or not on PATH: {}", e))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(last_stderr_line(&String::from_utf8_lossy(&out.stderr)))
    }
}

/// The last non-blank line cswap wrote to stderr: its reason for refusing.
pub(crate) fn last_stderr_line(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("cswap refused the setting")
        .trim()
        .to_string()
}

/// cswap's auto-switch settings: threshold, weeklyThreshold, strategy and
/// cooldownSeconds, from `cswap config list --json`.
#[tauri::command]
pub async fn autoswitch_get_settings() -> Result<serde_json::Value, String> {
    let out = super::cswap::run_cswap(&["config", "list", "--json"]).await?;
    autoswitch_settings_from(&out)
}

/// The `autoswitch.*` entries of `cswap config list --json`, keyed without
/// the prefix.
pub(crate) fn autoswitch_settings_from(out: &str) -> Result<serde_json::Value, String> {
    let list: serde_json::Value =
        serde_json::from_str(out).map_err(|e| format!("cswap config list --json was not valid JSON: {}", e))?;
    let mut settings = serde_json::Map::new();
    for item in list.get("settings").and_then(|s| s.as_array()).into_iter().flatten() {
        let Some(key) = item.get("key").and_then(|k| k.as_str()) else { continue };
        if let Some(name) = key.strip_prefix("autoswitch.") {
            settings.insert(name.to_string(), item.get("value").cloned().unwrap_or(serde_json::Value::Null));
        }
    }
    Ok(serde_json::Value::Object(settings))
}

/// Saves the switch lines and strategy in cswap's settings, then restarts
/// opcode's loop so it uses them. `weekly_threshold` None means the 7-day
/// window uses the same line as the 5-hour one.
#[tauri::command]
pub async fn autoswitch_save_settings(
    app: AppHandle,
    state: tauri::State<'_, AutoSwitchState>,
    threshold: f64,
    weekly_threshold: Option<f64>,
    strategy: String,
) -> Result<serde_json::Value, String> {
    run_cswap_checked(&["config", "set", "autoswitch.threshold", &threshold.to_string()]).await?;
    match weekly_threshold {
        Some(pct) => run_cswap_checked(&["config", "set", "autoswitch.weeklyThreshold", &pct.to_string()]).await?,
        None => run_cswap_checked(&["config", "unset", "autoswitch.weeklyThreshold"]).await?,
    }
    run_cswap_checked(&["config", "set", "autoswitch.strategy", &strategy]).await?;
    let running = state.inner.lock().map(|g| g.pid.is_some()).unwrap_or(false);
    if running {
        start_loop(&app, &state);
    }
    autoswitch_get_settings().await
}

/// Switches to an account now: `cswap switch N --json`.
#[tauri::command]
pub async fn cswap_switch_to(account: u32) -> Result<serde_json::Value, String> {
    let out = super::cswap::run_cswap(&["switch", &account.to_string(), "--json"]).await?;
    switch_result(&out)
}

/// Switches to the account cswap rates best: `cswap switch --strategy best
/// --json`. `switched` is false when the active account is already the best
/// one, which after a usage limit means no account has room.
#[tauri::command]
pub async fn cswap_switch_best() -> Result<serde_json::Value, String> {
    let out = super::cswap::run_cswap(&["switch", "--strategy", "best", "--json"]).await?;
    switch_result(&out)
}

/// Reads `cswap switch --json`; cswap's `{"error": {"message"}}` payload
/// becomes an error carrying that message.
pub(crate) fn switch_result(out: &str) -> Result<serde_json::Value, String> {
    let value: serde_json::Value =
        serde_json::from_str(out.trim()).map_err(|e| format!("cswap switch --json was not valid JSON: {}", e))?;
    if let Some(message) = value.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()) {
        return Err(message.to_string());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_loop_is_recognised() {
        assert!(is_auto_loop("C:\\Users\\me\\.local\\bin\\cswap.exe auto"));
        assert!(is_auto_loop("\"C:\\Program Files\\cswap.exe\" auto --json --threshold 85"));
        assert!(is_auto_loop("cswap --debug auto"));
    }

    #[test]
    fn one_off_and_other_commands_are_not_loops() {
        assert!(!is_auto_loop("cswap auto --once --dry-run --json"));
        assert!(!is_auto_loop("cswap auto --once"));
        assert!(!is_auto_loop("cswap list --json"));
        assert!(!is_auto_loop("cswap switch 2 --json"));
        assert!(!is_auto_loop("cswap"));
        assert!(!is_auto_loop("cswap auto --help"));
        assert!(!is_auto_loop("notepad.exe auto"));
    }

    #[test]
    fn listing_skips_own_process() {
        let listing = "101\tC:\\bin\\cswap.exe auto\r\n202\tC:\\bin\\cswap.exe auto --json\r\n303\tC:\\bin\\cswap.exe list --json\r\n\r\n";
        assert_eq!(auto_loops_in(listing, Some(202)), vec![101]);
        assert_eq!(auto_loops_in(listing, None), vec![101, 202]);
        assert!(auto_loops_in("", None).is_empty());
    }

    #[test]
    fn ps_listing_is_read() {
        let listing = "  4242 /usr/bin/python3 /home/me/.local/bin/cswap auto\n  77 cswap auto --once\n";
        assert_eq!(auto_loops_in(listing, None), vec![4242]);
        assert!(auto_loops_in("  9 /usr/bin/python3 -m http.server auto\n", None).is_empty());
    }

    #[test]
    fn error_events_give_their_message() {
        let e = serde_json::json!({"event": "error", "message": "network down", "transient": true});
        assert_eq!(event_error(&e).as_deref(), Some("network down"));
        assert_eq!(event_error(&serde_json::json!({"event": "poll"})), None);
    }

    /// `cswap config list --json` as cswap 1.3.0b1 prints it, cut down.
    const CONFIG: &str = r#"{
  "schemaVersion": 1,
  "path": "C:\\Users\\me\\.claude-swap-backup\\settings.json",
  "settings": [
    { "key": "autoswitch.threshold", "value": 97.0, "isSet": true },
    { "key": "autoswitch.weeklyThreshold", "value": 50.0, "isSet": true },
    { "key": "autoswitch.cooldownSeconds", "value": 300.0, "isSet": false },
    { "key": "autoswitch.strategy", "value": "best", "isSet": true },
    { "key": "autoswitch.model", "value": null, "isSet": false },
    { "key": "ui.theme", "value": "auto", "isSet": false }
  ],
  "unrecognized": []
}"#;

    #[test]
    fn autoswitch_settings_are_read_without_their_prefix() {
        let s = autoswitch_settings_from(CONFIG).unwrap();
        assert_eq!(s["threshold"], 97.0);
        assert_eq!(s["weeklyThreshold"], 50.0);
        assert_eq!(s["strategy"], "best");
        assert_eq!(s["cooldownSeconds"], 300.0);
        assert!(s.get("model").unwrap().is_null());
        assert!(s.get("ui.theme").is_none() && s.get("theme").is_none());
    }

    #[test]
    fn an_unset_weekly_line_reads_as_null() {
        let out = r#"{"schemaVersion":1,"settings":[{"key":"autoswitch.threshold","value":90.0,"isSet":false},{"key":"autoswitch.weeklyThreshold","value":null,"isSet":false}]}"#;
        let s = autoswitch_settings_from(out).unwrap();
        assert_eq!(s["threshold"], 90.0);
        assert!(s["weeklyThreshold"].is_null());
    }

    #[test]
    fn unreadable_settings_are_an_error() {
        assert!(autoswitch_settings_from("Usage: cswap config ...").is_err());
        assert_eq!(autoswitch_settings_from(r#"{"schemaVersion":1}"#).unwrap(), serde_json::json!({}));
    }

    #[test]
    fn a_switch_gives_cswaps_answer() {
        let v = switch_result(r#"{"schemaVersion":1,"switched":true,"from":2,"to":3,"reason":"switched","message":"Switched to Account-3"}"#).unwrap();
        assert_eq!(v["switched"], true);
        let v = switch_result("{\"schemaVersion\":1,\"switched\":false,\"reason\":\"already-active\"}\r\n").unwrap();
        assert_eq!(v["reason"], "already-active");
    }

    #[test]
    fn a_refused_switch_is_an_error_with_cswaps_message() {
        let out = r#"{"schemaVersion":1,"error":{"type":"AccountNotFound","message":"No account 7"}}"#;
        assert_eq!(switch_result(out).unwrap_err(), "No account 7");
        assert!(switch_result("Traceback (most recent call last):").is_err());
    }

    #[test]
    fn a_refused_setting_gives_cswaps_last_line() {
        assert_eq!(last_stderr_line("Warning: x\nError: threshold must be at most 99.9\n\n"), "Error: threshold must be at most 99.9");
        assert_eq!(last_stderr_line("  \r\n"), "cswap refused the setting");
    }

    #[test]
    fn config_defaults_to_on() {
        let dir = std::env::temp_dir().join(format!("opcode-autoswitch-{}", std::process::id()));
        let path = dir.join("autoswitch.json");
        assert!(AutoSwitchConfig::load(&path).enabled);
        AutoSwitchConfig { enabled: false }.save(&path).unwrap();
        assert!(!AutoSwitchConfig::load(&path).enabled);
        std::fs::write(&path, "{}").unwrap();
        assert!(AutoSwitchConfig::load(&path).enabled);
        let _ = std::fs::remove_dir_all(dir);
    }
}
