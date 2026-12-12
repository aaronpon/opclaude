//! The chat process opcode keeps running while Telegram is on.
//!
//! opcode otherwise starts one `claude -p` process per prompt. With Telegram
//! on it keeps the chat's process running with `--input-format stream-json`
//! and writes later prompts to its stdin, so a Telegram message can start a
//! turn between prompts typed in the window. Two modes use it:
//!
//! - Bridge (`telegram_bridge.rs`): opcode reads the bot and writes each
//!   message to this process as a prompt.
//! - Plugin: Claude Code's Telegram plugin passes messages in through its
//!   channel, which Claude Code accepts only into a running session that has
//!   registered it.
//!
//! In plugin mode the channel is turned on with the stream-json `channel_enable` control
//! request. Headless Claude Code ignores `--dangerously-load-development-channels`
//! and accepts a channel plugin only from its approved list, which names
//! `telegram@claude-plugins-official` (read from Claude Code 2.1.336).
//!
//! Telegram hands each bot's messages to one poller, and every Claude Code
//! process with the plugin enabled polls. So the plugin is switched on with
//! `--settings` for the chat process only, and off for every other process
//! opcode starts.

use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tauri::State;
use tokio::io::AsyncWriteExt;
use tokio::process::ChildStdin;
use tokio::sync::Mutex;

pub const TELEGRAM_PLUGIN: &str = "telegram@claude-plugins-official";
const TELEGRAM_SERVER: &str = "plugin:telegram:telegram";
const REQUEST_PREFIX: &str = "opcode-telegram-";
const ENABLE_ATTEMPTS: u32 = 20;

/// `--settings` arguments that turn the Telegram plugin on or off for one process.
pub fn plugin_settings_args(on: bool) -> Vec<String> {
    vec![
        "--settings".to_string(),
        json!({ "enabledPlugins": { TELEGRAM_PLUGIN: on } }).to_string(),
    ]
}

/// What the stdout reader learns about the running chat process.
#[derive(Default)]
pub struct LiveShared {
    pub alive: bool,
    pub session_id: Option<String>,
    pub channel_on: bool,
    pub channel_error: Option<String>,
    channel_reply: Option<Result<(), String>>,
    /// A turn has produced output and its `result` has not arrived yet.
    pub turn_open: bool,
    /// What the process was started with, for the bridge's connected chat.
    pub project_path: String,
    pub model: String,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    /// Started with Claude in Chrome (`--chrome`).
    pub chrome: bool,
    /// The channel of the window prompt now running (see `claude.rs`, `RunChannel`).
    pub channel: Option<String>,
    inits_seen: u32,
    started_at: Option<chrono::DateTime<chrono::Utc>>,
    last_channel_uuid: Option<String>,
}

impl LiveShared {
    pub fn new(
        project_path: &str,
        model: &str,
        effort: &Option<String>,
        permission_mode: &Option<String>,
    ) -> Arc<StdMutex<Self>> {
        Arc::new(StdMutex::new(Self {
            alive: true,
            project_path: project_path.to_string(),
            model: model.to_string(),
            effort: effort.clone(),
            permission_mode: permission_mode.clone(),
            started_at: Some(chrono::Utc::now()),
            ..Self::default()
        }))
    }
}

/// What to do with one line of the chat process's stdout.
pub struct Observed {
    /// Pass the line on to the chat.
    pub forward: bool,
    /// The line ends a turn; `Some(success)`.
    pub turn_done: Option<bool>,
    /// The turn's final text, when it ends.
    pub result_text: String,
    /// The turn failed because the account ran out of usage, or its sign-in
    /// expired: switching to another account can help either way.
    pub usage_limit: bool,
    /// The line starts a turn opcode did not ask for: a channel message.
    pub channel_turn: bool,
    /// The line is the session's `init`.
    pub init: bool,
}

impl Observed {
    fn forward(forward: bool) -> Self {
        Self {
            forward,
            turn_done: None,
            result_text: String::new(),
            usage_limit: false,
            channel_turn: false,
            init: false,
        }
    }
}

/// Whether a failed turn's `result` reports a used-up account: HTTP 429, or a
/// message about a usage or rate limit.
pub fn is_usage_limit(msg: &Value) -> bool {
    if msg["is_error"] != true && msg["subtype"] == "success" {
        return false;
    }
    if msg["api_error_status"].as_i64() == Some(429) {
        return true;
    }
    let text = msg["result"].as_str().unwrap_or("").to_lowercase();
    ["usage limit", "rate limit", "hit your limit", "limit reached", "out of usage"]
        .iter()
        .any(|phrase| text.contains(phrase))
}

/// Whether a failed turn's `result` reports an account whose sign-in no
/// longer works: HTTP 401, or Claude Code's messages for it ("Failed to
/// authenticate. API Error: 401 OAuth token has expired...", read from
/// Claude Code 2.1.346; "Invalid API key · Please run /login"). Another
/// cswap account can take over, as for a usage limit.
pub fn is_login_expired(msg: &Value) -> bool {
    if msg["is_error"] != true && msg["subtype"] == "success" {
        return false;
    }
    if msg["api_error_status"].as_i64() == Some(401) {
        return true;
    }
    let text = msg["result"].as_str().unwrap_or("").to_lowercase();
    ["failed to authenticate", "oauth token has expired", "please run /login", "invalid api key"]
        .iter()
        .any(|phrase| text.contains(phrase))
}

/// Records what a stdout line says about the session, the channel and the turn.
pub fn observe(shared: &StdMutex<LiveShared>, msg: &Value) -> Observed {
    let mut s = shared.lock().unwrap();
    match msg["type"].as_str() {
        Some("control_response") => {
            let response = &msg["response"];
            let ours = response["request_id"]
                .as_str()
                .map_or(false, |id| id.starts_with(REQUEST_PREFIX));
            if ours {
                s.channel_reply = Some(if response["subtype"] == "success" {
                    Ok(())
                } else {
                    Err(response["error"].as_str().unwrap_or("unknown error").to_string())
                });
            }
            Observed::forward(false)
        }
        Some("result") => {
            s.turn_open = false;
            let success = msg["is_error"] != true && msg["subtype"] == "success";
            Observed {
                turn_done: Some(success),
                result_text: msg["result"].as_str().unwrap_or("").to_string(),
                usage_limit: is_usage_limit(msg) || is_login_expired(msg),
                ..Observed::forward(true)
            }
        }
        kind => {
            let mut forward = true;
            let mut channel_turn = false;
            let init = kind == Some("system") && msg["subtype"] == "init";
            if init {
                if let Some(id) = msg["session_id"].as_str() {
                    s.session_id = Some(id.to_string());
                }
                // Each turn of a running process repeats `init`; the chat shows
                // the first one only.
                s.inits_seen += 1;
                forward = s.inits_seen == 1;
                channel_turn = !s.turn_open;
            }
            // Claude Code 2.1.337 reports background tasks (`task_updated`,
            // `background_tasks_changed`, ...) as `system` messages, also
            // between turns; only `init` among those starts a turn.
            if kind != Some("system") || init {
                s.turn_open = true;
            }
            Observed { channel_turn, init, ..Observed::forward(forward) }
        }
    }
}

/// Finds the Telegram message that started a turn, as the session transcript
/// records it, so the chat can show it: the stream-json output carries Claude's
/// answer but not the channel message (Claude Code 2.1.336 queues it as a meta
/// prompt). Returns the transcript line, which the chat renders as a Telegram
/// bubble. Waits briefly, since the transcript may be written after the turn
/// starts.
pub async fn channel_message_line(
    shared: &StdMutex<LiveShared>,
    projects_dir: &Path,
    project_path: &str,
) -> Option<String> {
    let (session_id, started_at) = {
        let s = shared.lock().unwrap();
        (s.session_id.clone()?, s.started_at?)
    };
    let path = transcript_path(projects_dir, project_path, &session_id)?;
    for _ in 0..15 {
        let found = tokio::task::spawn_blocking({
            let path = path.clone();
            move || latest_channel_entry(&path)
        })
        .await
        .ok()
        .flatten();
        if let Some((uuid, timestamp, line)) = found {
            let mut s = shared.lock().unwrap();
            if timestamp >= started_at && s.last_channel_uuid.as_deref() != Some(uuid.as_str()) {
                s.last_channel_uuid = Some(uuid);
                return Some(line);
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    None
}

/// Claude Code stores a session under its project path with every character
/// that is not a letter or digit replaced by `-`. Other projects are searched
/// if that folder does not hold it.
fn transcript_path(projects_dir: &Path, project_path: &str, session_id: &str) -> Option<PathBuf> {
    let file = format!("{}.jsonl", session_id);
    let encoded: String = project_path
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let direct = projects_dir.join(encoded).join(&file);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(projects_dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join(&file))
        .find(|path| path.is_file())
}

/// The newest Telegram message in the last part of a transcript:
/// `(uuid, timestamp, line)`.
fn latest_channel_entry(
    path: &Path,
) -> Option<(String, chrono::DateTime<chrono::Utc>, String)> {
    const TAIL_BYTES: u64 = 512 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes)
        .lines().rev().find_map(|line| {
        let entry: Value = serde_json::from_str(line).ok()?;
        if entry["type"] != "user" || entry["origin"]["kind"] != "channel" || entry["origin"]["server"] != TELEGRAM_SERVER {
            return None;
        }
        let uuid = entry["uuid"].as_str()?.to_string();
        let timestamp = entry["timestamp"].as_str()?.parse().ok()?;
        Some((uuid, timestamp, line.to_string()))
    })
}

/// The chat process opcode keeps running while Telegram is on.
pub struct LiveSession {
    stdin: Arc<Mutex<ChildStdin>>,
    pid: u32,
    project_path: String,
    model: String,
    effort: Option<String>,
    started_for: Option<String>,
    shared: Arc<StdMutex<LiveShared>>,
    /// `cswap::account_switches()` when the process started: it keeps that
    /// account's sign-in until it exits.
    switches: u64,
}

#[derive(Default)]
pub struct LiveSessionState(Mutex<Option<LiveSession>>);

fn user_line(prompt: &str) -> String {
    json!({ "type": "user", "message": { "role": "user", "content": prompt } }).to_string()
}

async fn write_line(stdin: &Mutex<ChildStdin>, line: &str) -> std::io::Result<()> {
    let mut stdin = stdin.lock().await;
    stdin.write_all(line.as_bytes()).await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await
}

impl LiveSessionState {
    /// Sends the prompt to the running chat process if it is the one for this
    /// session, project, model, effort, permission mode and browser control.
    /// Returns whether it did.
    pub async fn send_if_matches(
        &self,
        session_id: &str,
        project_path: &str,
        model: &str,
        effort: &Option<String>,
        permission_mode: &Option<String>,
        chrome: bool,
        prompt: &str,
        channel: Option<String>,
    ) -> bool {
        let guard = self.0.lock().await;
        let Some(live) = guard.as_ref() else { return false };
        let matches = {
            let s = live.shared.lock().unwrap();
            s.alive
                && s.permission_mode == *permission_mode
                && s.chrome == chrome
                && (s.session_id.as_deref() == Some(session_id)
                    || live.started_for.as_deref() == Some(session_id))
        } && live.project_path == project_path
            && live.model == model
            && live.effort == *effort
            && live.switches == super::cswap::account_switches();
        if !matches {
            return false;
        }
        if write_line(&live.stdin, &user_line(prompt)).await.is_err() {
            return false;
        }
        let mut s = live.shared.lock().unwrap();
        s.turn_open = true;
        if channel.is_some() {
            s.channel = channel;
        }
        true
    }

    /// Whether a chat process is running.
    pub async fn is_running(&self) -> bool {
        self.0.lock().await.as_ref().map_or(false, |live| live.shared.lock().unwrap().alive)
    }

    /// The running chat process's ID.
    pub async fn pid(&self) -> Option<u32> {
        self.0.lock().await.as_ref().map(|live| live.pid)
    }

    /// Sends a stream-json control request (such as `interrupt`) to the chat process.
    pub async fn send_control(&self, request: Value) {
        let guard = self.0.lock().await;
        if let Some(live) = guard.as_ref() {
            let line = json!({ "type": "control_request", "request_id": "opcode-control", "request": request });
            let _ = write_line(&live.stdin, &line.to_string()).await;
        }
    }

    /// Lets go of the running chat process. Closing its stdin makes Claude Code
    /// finish the turn in progress and exit.
    /// Lets the chat process go, so the next prompt starts its own. Dropping
    /// it closes the process's stdin, which ends the process once it has
    /// nothing left to do. A turn still running is allowed to finish first,
    /// so a prompt in another chat never cuts this chat's turn off.
    pub async fn clear(&self) {
        let Some(live) = self.0.lock().await.take() else { return };
        let busy = |live: &LiveSession| {
            let s = live.shared.lock().unwrap();
            s.alive && s.turn_open
        };
        if busy(&live) {
            tokio::spawn(async move {
                while busy(&live) {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                drop(live);
            });
        }
    }

    /// Adopts a freshly spawned chat process: sends the first prompt, then in
    /// plugin mode turns the Telegram channel on.
    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        &self,
        stdin: ChildStdin,
        pid: u32,
        project_path: String,
        model: String,
        effort: Option<String>,
        started_for: Option<String>,
        shared: Arc<StdMutex<LiveShared>>,
        prompt: &str,
        plugin_channel: bool,
    ) -> Result<(), String> {
        let stdin = Arc::new(Mutex::new(stdin));
        write_line(&stdin, &user_line(prompt))
            .await
            .map_err(|e| format!("Could not send the prompt to Claude Code: {}", e))?;
        shared.lock().unwrap().turn_open = true;
        if plugin_channel {
            tokio::spawn(enable_channel(stdin.clone(), shared.clone()));
        }
        *self.0.lock().await = Some(LiveSession {
            stdin,
            pid,
            project_path,
            model,
            effort,
            started_for,
            shared,
            switches: super::cswap::account_switches(),
        });
        Ok(())
    }
}

/// Sends `channel_enable` until Claude Code accepts it. The plugin's MCP server
/// connects in the background, and until it has, the request is refused with
/// "is not connected", so that reply is retried.
async fn enable_channel(stdin: Arc<Mutex<ChildStdin>>, shared: Arc<StdMutex<LiveShared>>) {
    for attempt in 1..=ENABLE_ATTEMPTS {
        {
            let mut s = shared.lock().unwrap();
            if !s.alive {
                return;
            }
            s.channel_reply = None;
        }
        let request = json!({
            "type": "control_request",
            "request_id": format!("{}{}", REQUEST_PREFIX, attempt),
            "request": { "subtype": "channel_enable", "serverName": TELEGRAM_SERVER },
        });
        if write_line(&stdin, &request.to_string()).await.is_err() {
            return;
        }

        let mut reply = None;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let s = shared.lock().unwrap();
            if !s.alive {
                return;
            }
            if let Some(r) = s.channel_reply.clone() {
                reply = Some(r);
                break;
            }
        }

        let retry = {
            let mut s = shared.lock().unwrap();
            match reply {
                Some(Ok(())) => {
                    s.channel_on = true;
                    s.channel_error = None;
                    false
                }
                Some(Err(e)) => {
                    let retry = e.contains("not connected");
                    s.channel_error = Some(e);
                    retry
                }
                None => {
                    s.channel_error = Some(
                        "Claude Code did not answer the request to turn Telegram on".to_string(),
                    );
                    false
                }
            }
        };
        if !retry {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramStatus {
    /// A chat process is running with the Telegram plugin on.
    pub running: bool,
    /// Claude Code accepted the channel, so Telegram messages reach that chat.
    pub connected: bool,
    pub session_id: Option<String>,
    pub project_path: Option<String>,
    pub error: Option<String>,
}

#[tauri::command]
pub async fn telegram_status(state: State<'_, LiveSessionState>) -> Result<TelegramStatus, String> {
    let guard = state.0.lock().await;
    let Some(live) = guard.as_ref() else {
        return Ok(TelegramStatus {
            running: false,
            connected: false,
            session_id: None,
            project_path: None,
            error: None,
        });
    };
    let s = live.shared.lock().unwrap();
    Ok(TelegramStatus {
        running: s.alive,
        connected: s.alive && s.channel_on,
        session_id: s.session_id.clone().or_else(|| live.started_for.clone()),
        project_path: Some(live.project_path.clone()),
        error: if s.channel_on { None } else { s.channel_error.clone() },
    })
}

/// Whether the chat process kept running for `session_id` is in a turn:
/// `None` when no such process runs (a one-shot process may), `Some(false)`
/// when it is waiting for the next prompt.
#[tauri::command]
pub async fn live_session_turn_open(
    state: State<'_, LiveSessionState>,
    session_id: String,
) -> Result<Option<bool>, String> {
    let guard = state.0.lock().await;
    let Some(live) = guard.as_ref() else { return Ok(None) };
    let s = live.shared.lock().unwrap();
    let ours = s.session_id.as_deref() == Some(session_id.as_str())
        || live.started_for.as_deref() == Some(session_id.as_str());
    Ok((ours && s.alive).then_some(s.turn_open))
}

/// Ends the chat process when opcode exits, so it stops holding the bot.
/// Jobs its tools started in the background keep running.
pub fn stop_on_exit(state: &LiveSessionState) {
    if let Some(live) = state.0.blocking_lock().take() {
        #[cfg(windows)]
        crate::process::session_tree::end_session_tree(live.pid);
        #[cfg(not(windows))]
        {
            let _ = std::process::Command::new("kill")
                .arg(live.pid.to_string())
                .output();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> Arc<StdMutex<LiveShared>> {
        LiveShared::new("C:/p", "opus", &None, &None)
    }

    #[test]
    fn a_turn_ends_with_its_result_text() {
        let s = shared();
        observe(&s, &json!({ "type": "system", "subtype": "init", "session_id": "abc" }));
        let o = observe(&s, &json!({ "type": "result", "subtype": "success", "is_error": false, "result": "Done." }));
        assert_eq!(o.turn_done, Some(true));
        assert_eq!(o.result_text, "Done.");
        assert!(!o.usage_limit);
        assert!(!s.lock().unwrap().turn_open);
        assert_eq!(s.lock().unwrap().session_id.as_deref(), Some("abc"));
    }

    #[test]
    fn expired_sign_ins_are_recognised() {
        // What Claude Code 2.1.346 printed for a 401 from the API
        let expired = json!({ "type": "result", "subtype": "success", "is_error": true, "api_error_status": 401,
            "result": "Failed to authenticate. API Error: 401 OAuth token has expired. Please obtain a new token or refresh your existing token." });
        assert!(is_login_expired(&expired));
        assert!(is_login_expired(&json!({ "type": "result", "is_error": true, "result": "Invalid API key · Please run /login" })));
        assert!(!is_login_expired(&json!({ "type": "result", "subtype": "success", "is_error": false, "result": "run /login to sign in" })));
        assert!(!is_login_expired(&json!({ "type": "result", "is_error": true, "api_error_status": 429, "result": "" })));
    }

    #[test]
    fn usage_limits_are_recognised() {
        assert!(is_usage_limit(&json!({ "type": "result", "is_error": true, "api_error_status": 429, "result": "" })));
        assert!(is_usage_limit(&json!({ "type": "result", "is_error": true, "result": "Claude AI usage limit reached|1733313600" })));
        assert!(is_usage_limit(&json!({ "type": "result", "subtype": "success", "is_error": true, "result": "You've hit your limit · resets 3pm" })));
        // A successful answer that mentions limits is not one.
        assert!(!is_usage_limit(&json!({ "type": "result", "subtype": "success", "is_error": false, "result": "the rate limit is 5/s" })));
        assert!(!is_usage_limit(&json!({ "type": "result", "is_error": true, "result": "API Error: 500" })));
    }

    #[test]
    fn only_the_first_init_is_shown_and_later_ones_mark_channel_turns() {
        let s = shared();
        s.lock().unwrap().turn_open = true; // opcode wrote the first prompt
        let first = observe(&s, &json!({ "type": "system", "subtype": "init", "session_id": "abc" }));
        assert!(first.forward && first.init && !first.channel_turn);
        observe(&s, &json!({ "type": "result", "subtype": "success", "result": "ok" }));

        // A turn opcode did not start (a plugin channel message).
        let second = observe(&s, &json!({ "type": "system", "subtype": "init", "session_id": "abc" }));
        assert!(!second.forward && second.init && second.channel_turn);
    }

    #[test]
    fn background_task_news_between_turns_opens_no_turn() {
        let s = shared();
        observe(&s, &json!({ "type": "system", "subtype": "init", "session_id": "abc" }));
        observe(&s, &json!({ "type": "result", "subtype": "success", "result": "ok" }));
        let o = observe(&s, &json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] }));
        assert!(o.forward);
        assert!(!s.lock().unwrap().turn_open);
        observe(&s, &json!({ "type": "assistant", "message": { "content": [] } }));
        assert!(s.lock().unwrap().turn_open);
    }

    #[test]
    fn control_replies_stay_in_the_backend() {
        let s = shared();
        let o = observe(&s, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "opcode-telegram-1" } }));
        assert!(!o.forward);
        assert_eq!(s.lock().unwrap().channel_reply, Some(Ok(())));
        let o = observe(&s, &json!({ "type": "control_response", "response": { "subtype": "error", "request_id": "opcode-telegram-2", "error": "server plugin:telegram:telegram is not connected" } }));
        assert!(!o.forward);
        assert_eq!(
            s.lock().unwrap().channel_reply,
            Some(Err("server plugin:telegram:telegram is not connected".to_string()))
        );
    }

    #[test]
    fn the_plugin_is_switched_per_process() {
        assert_eq!(
            plugin_settings_args(false),
            vec!["--settings".to_string(), r#"{"enabledPlugins":{"telegram@claude-plugins-official":false}}"#.to_string()]
        );
    }
}
