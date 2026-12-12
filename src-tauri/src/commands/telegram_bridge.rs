//! opcode's own Telegram bridge.
//!
//! opcode reads the bot's messages itself (Bot API `getUpdates`), hands each
//! one to the chat you last used as a prompt, and sends Claude's final answer
//! back. It needs no Claude Code plugin or channel, so it works with any
//! account cswap switches to and does not depend on Claude Code's channel
//! allowlist. When to deliver what is decided by `telegram_bridge_core.rs`;
//! this module does the I/O.
//!
//! The bot token and the allowlist are the Telegram plugin's own files
//! (`~/.claude/channels/telegram/.env` and `access.json`), read again on every
//! poll, so `/telegram:configure` and `/telegram:access` keep working. Only
//! users already on the allowlist are heard; pairing needs the plugin.
//!
//! Telegram gives a bot's messages to one reader at a time. While the bridge
//! runs, every Claude process opcode starts has the Telegram plugin turned
//! off, and a Claude Code session elsewhere with the plugin on takes messages
//! away from it (the status shows this as a conflict).

use super::cswap::run_cswap;
use super::telegram::LiveSessionState;
use super::telegram_bridge_core::{split_message, Action, BridgeCore, Event, Incoming};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex as StdMutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tokio::sync::mpsc;

const API: &str = "https://api.telegram.org";

/// The Bot API server: Telegram's, or a self-hosted `telegram-bot-api`
/// server named in `TELEGRAM_API_BASE` (also how the end-to-end test points
/// the bridge at a stand-in).
fn api_base() -> String {
    std::env::var("TELEGRAM_API_BASE")
        .ok()
        .map(|b| b.trim_end_matches('/').to_string())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| API.to_string())
}
const POLL_TIMEOUT_SECS: u64 = 25;
const TICK: Duration = Duration::from_secs(4);

/// How Telegram reaches opcode chats.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum TelegramMode {
    /// opcode reads the bot itself (this module).
    #[default]
    Bridge,
    /// The Claude Code Telegram plugin's channel (`telegram.rs`).
    Plugin,
    Off,
}

/// The chat Telegram messages go to: the one you last sent a prompt in.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub project_path: String,
    pub session_id: String,
    pub model: String,
    pub effort: Option<String>,
    /// Saved by builds before permission modes existed without this field,
    /// which reads as the default (bypass).
    #[serde(default)]
    pub permission_mode: Option<String>,
}

/// Kept in opcode's data folder, so the mode and the connected chat survive a
/// restart of opcode.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BridgeConfig {
    #[serde(default)]
    pub mode: TelegramMode,
    #[serde(default)]
    pub binding: Option<Binding>,
}

impl BridgeConfig {
    /// A missing or unreadable file gives the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, path)
    }
}

#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollStatus {
    pub polling: bool,
    pub bot: Option<String>,
    pub error: Option<String>,
}

pub struct BridgeState {
    core: StdMutex<BridgeCore>,
    config: StdMutex<BridgeConfig>,
    config_path: PathBuf,
    poll: StdMutex<PollStatus>,
    api: StdMutex<Option<Api>>,
    tx: mpsc::UnboundedSender<Action>,
    rx: StdMutex<Option<mpsc::UnboundedReceiver<Action>>>,
}

impl BridgeState {
    pub fn new(config_path: PathBuf) -> Self {
        let config = BridgeConfig::load(&config_path);
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            core: StdMutex::new(BridgeCore::new(config.binding.is_some())),
            config: StdMutex::new(config),
            config_path,
            poll: StdMutex::new(PollStatus::default()),
            api: StdMutex::new(None),
            tx,
            rx: StdMutex::new(Some(rx)),
        }
    }

    pub fn mode(&self) -> TelegramMode {
        self.config.lock().unwrap().mode
    }

    pub fn binding(&self) -> Option<Binding> {
        self.config.lock().unwrap().binding.clone()
    }

    fn update_config(&self, change: impl FnOnce(&mut BridgeConfig)) {
        let mut config = self.config.lock().unwrap();
        let before = config.clone();
        change(&mut config);
        if *config != before {
            if let Err(e) = config.save(&self.config_path) {
                log::warn!("Could not save the Telegram settings: {}", e);
            }
        }
    }
}

/// The current mode, or `Off` before the bridge state exists.
pub fn mode(app: &AppHandle) -> TelegramMode {
    app.try_state::<BridgeState>().map_or(TelegramMode::Off, |s| s.mode())
}

/// Passes an event to the bridge when it is the active mode.
pub fn notify(app: &AppHandle, event: Event) {
    let Some(state) = app.try_state::<BridgeState>() else { return };
    if state.mode() != TelegramMode::Bridge {
        return;
    }
    let actions = state.core.lock().unwrap().handle(event);
    for action in actions {
        let _ = state.tx.send(action);
    }
}

/// Makes this Claude Code chat the chat Telegram messages go to.
pub fn bind(app: &AppHandle, binding: Binding) {
    bind_agent(app, binding, false);
}

/// Makes this chat the one Telegram messages go to; `codex` says it runs
/// Codex.
pub fn bind_agent(app: &AppHandle, binding: Binding, codex: bool) {
    let Some(state) = app.try_state::<BridgeState>() else { return };
    state.update_config(|c| c.binding = Some(binding));
    let mut core = state.core.lock().unwrap();
    core.set_binding(true);
    core.set_codex(codex);
}

/// Starts the poll, action and typing loops. Call once at startup.
pub fn start(app: AppHandle) {
    let Some(state) = app.try_state::<BridgeState>() else { return };
    let Some(rx) = state.rx.lock().unwrap().take() else { return };
    tauri::async_runtime::spawn(action_loop(app.clone(), rx));
    tauri::async_runtime::spawn(poll_loop(app.clone()));
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            notify(&app, Event::Tick);
        }
    });
}

// ---------------------------------------------------------------------------
// The plugin's files

/// The Telegram plugin's state folder, as its server.ts resolves it.
pub fn state_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TELEGRAM_STATE_DIR") {
        return Some(PathBuf::from(dir));
    }
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".claude")))?;
    Some(config.join("channels").join("telegram"))
}

/// `TELEGRAM_BOT_TOKEN` from the environment or the plugin's `.env`.
pub fn read_token(dir: &Path) -> Option<String> {
    if let Ok(token) = std::env::var("TELEGRAM_BOT_TOKEN") {
        if !token.trim().is_empty() {
            return Some(token.trim().to_string());
        }
    }
    let text = std::fs::read_to_string(dir.join(".env")).ok()?;
    parse_env_token(&text)
}

fn parse_env_token(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("TELEGRAM_BOT_TOKEN=")?;
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// The user IDs in the plugin's `access.json` `allowFrom`.
pub fn read_allowlist(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("access.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v["allowFrom"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|id| match id {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .collect()
}

/// The parts of a Bot API update the bridge uses. Edits, channel posts and
/// other update kinds give `None`.
pub fn parse_update(update: &Value) -> Option<Incoming> {
    let message = update.get("message")?;
    let from = message.get("from")?;
    let user = from["username"]
        .as_str()
        .or_else(|| from["first_name"].as_str())
        .unwrap_or("Telegram")
        .to_string();
    Some(Incoming {
        update_id: update["update_id"].as_i64()?,
        chat_id: message["chat"]["id"].as_i64()?,
        user_id: from["id"].as_i64()?,
        user,
        text: message["text"].as_str().map(str::to_string),
        private: message["chat"]["type"] == "private",
    })
}

// ---------------------------------------------------------------------------
// Bot API

#[derive(Clone)]
struct Api {
    http: reqwest::Client,
    token: String,
}

#[derive(Debug)]
struct ApiError {
    code: Option<i64>,
    description: String,
}

impl Api {
    fn new(token: String) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(POLL_TIMEOUT_SECS + 15))
            .build()
            .unwrap_or_default();
        Self { http, token }
    }

    async fn call(&self, method: &str, body: Value) -> Result<Value, ApiError> {
        let url = format!("{}/bot{}/{}", api_base(), self.token, method);
        let response = self
            .http
            .post(url)
            .json(&body)
            .send()
            .await
            // The URL holds the token: never let it reach an error message.
            .map_err(|e| ApiError { code: None, description: e.without_url().to_string() })?;
        let value: Value = response
            .json()
            .await
            .map_err(|e| ApiError { code: None, description: e.without_url().to_string() })?;
        if value["ok"] == true {
            Ok(value["result"].clone())
        } else {
            Err(ApiError {
                code: value["error_code"].as_i64(),
                description: value["description"].as_str().unwrap_or("unknown error").to_string(),
            })
        }
    }

    async fn send(&self, chat_id: i64, text: &str) {
        for part in split_message(text) {
            if let Err(e) = self.call("sendMessage", json!({ "chat_id": chat_id, "text": part })).await {
                log::warn!("Telegram sendMessage failed: {}", e.description);
            }
        }
    }
}

async fn poll_loop(app: AppHandle) {
    let mut offset: Option<i64> = None;
    let mut current_token: Option<String> = None;
    loop {
        let Some(state) = app.try_state::<BridgeState>() else { return };
        if state.mode() != TelegramMode::Bridge {
            state.poll.lock().unwrap().polling = false;
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }
        let Some(dir) = state_dir() else {
            tokio::time::sleep(Duration::from_secs(10)).await;
            continue;
        };
        let Some(token) = read_token(&dir) else {
            *state.poll.lock().unwrap() = PollStatus {
                polling: false,
                bot: None,
                error: Some("No Telegram bot token. Set one with /telegram:configure in Claude Code.".to_string()),
            };
            *state.api.lock().unwrap() = None;
            tokio::time::sleep(Duration::from_secs(10)).await;
            continue;
        };

        if current_token.as_deref() != Some(token.as_str()) {
            let api = Api::new(token.clone());
            let bot = api.call("getMe", json!({})).await.ok().and_then(|me| me["username"].as_str().map(str::to_string));
            state.poll.lock().unwrap().bot = bot;
            *state.api.lock().unwrap() = Some(api);
            current_token = Some(token);
            offset = None;
        }
        let Some(api) = state.api.lock().unwrap().clone() else { continue };

        let mut body = json!({ "timeout": POLL_TIMEOUT_SECS, "allowed_updates": ["message"] });
        if let Some(offset) = offset {
            body["offset"] = json!(offset);
        }
        match api.call("getUpdates", body).await {
            Ok(updates) => {
                {
                    let mut poll = state.poll.lock().unwrap();
                    poll.polling = true;
                    poll.error = None;
                }
                let allowlist = read_allowlist(&dir);
                for update in updates.as_array().cloned().unwrap_or_default() {
                    if let Some(id) = update["update_id"].as_i64() {
                        offset = Some(id + 1);
                    }
                    if let Some(msg) = parse_update(&update) {
                        let allowed = allowlist.contains(&msg.user_id.to_string());
                        notify(&app, Event::Update { msg, allowed });
                    }
                }
            }
            Err(e) => {
                let error = if e.code == Some(409) {
                    "Another program is reading this bot's messages (a Claude Code session with the Telegram plugin on?). Retrying.".to_string()
                } else {
                    format!("Telegram: {}", e.description)
                };
                {
                    let mut poll = state.poll.lock().unwrap();
                    poll.polling = false;
                    poll.error = Some(error);
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

async fn action_loop(app: AppHandle, mut rx: mpsc::UnboundedReceiver<Action>) {
    while let Some(action) = rx.recv().await {
        run_action(&app, action).await;
    }
}

async fn run_action(app: &AppHandle, action: Action) {
    let Some(state) = app.try_state::<BridgeState>() else { return };
    let api = state.api.lock().unwrap().clone();
    match action {
        Action::Deliver { prompt, .. } => {
            let Some(binding) = state.binding() else {
                notify(app, Event::DeliveryFailed { error: "no chat is connected".to_string() });
                return;
            };
            if let Err(error) = super::claude::deliver_bridge_prompt(app.clone(), binding, prompt).await {
                notify(app, Event::DeliveryFailed { error });
            }
        }
        Action::Send { chat_id, text } => {
            if let Some(api) = api {
                api.send(chat_id, &text).await;
            }
        }
        Action::Typing { chat_id } => {
            if let Some(api) = api {
                let _ = api.call("sendChatAction", json!({ "chat_id": chat_id, "action": "typing" })).await;
            }
        }
        Action::Status { chat_id } => {
            let text = status_text(app, &state).await;
            if let Some(api) = api {
                api.send(chat_id, &text).await;
            }
        }
        Action::Accounts { chat_id } => {
            let text = match run_cswap(&["list", "--json"]).await {
                Ok(out) => serde_json::from_str::<Value>(&out)
                    .map(|list| accounts_text(&list))
                    .unwrap_or_else(|e| format!("cswap list gave unreadable output: {}", e)),
                Err(e) => e,
            };
            if let Some(api) = api {
                api.send(chat_id, &text).await;
            }
        }
        Action::Switch { chat_id, target } => {
            let (_, summary) = switch_account(target.as_deref()).await;
            if let Some(api) = api {
                api.send(chat_id, &summary).await;
            }
        }
        Action::AutoSwitch => {
            let (ok, summary) = switch_account(None).await;
            notify(app, Event::SwitchDone { ok, summary });
        }
        Action::Interrupt => {
            app.state::<LiveSessionState>()
                .send_control(json!({ "subtype": "interrupt" }))
                .await;
            // A Codex chat runs a process per prompt and takes no control
            // messages: stop that process instead.
            if let Some(binding) = state.binding() {
                if bound_to_codex(&binding).await {
                    let _ = super::claude::cancel_claude_execution(app.clone(), Some(binding.session_id)).await;
                }
            }
        }
    }
}

/// Whether the connected chat is a Codex thread.
async fn bound_to_codex(binding: &Binding) -> bool {
    let id = binding.session_id.clone();
    tokio::task::spawn_blocking(move || super::coding_agents::agent_for_session(&id))
        .await
        .map_or(false, |agent| agent == super::coding_agents::AgentId::Codex)
}

/// Runs `cswap switch` (to `target`, or to the best account) and returns
/// whether the account changed and cswap's own message. On Windows and Linux a
/// running Claude Code picks up the new login on its next request (claude-swap
/// README, "Do you need to restart after switching?").
async fn switch_account(target: Option<&str>) -> (bool, String) {
    let args: Vec<&str> = match target {
        Some(t) => vec!["switch", t, "--json"],
        None => vec!["switch", "--strategy", "best", "--json"],
    };
    match run_cswap(&args).await {
        Ok(out) => switch_summary(&out),
        Err(e) => (false, e),
    }
}

/// Reads `cswap switch --json`: `{switched, message}`, or `{error: {message}}`.
pub fn switch_summary(out: &str) -> (bool, String) {
    let Ok(value) = serde_json::from_str::<Value>(out) else {
        return (false, "cswap gave unreadable output".to_string());
    };
    if let Some(error) = value.get("error") {
        let message = error["message"].as_str().unwrap_or("cswap could not switch accounts");
        return (false, message.to_string());
    }
    let switched = value["switched"] == true;
    let message = value["message"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| if switched { "Switched accounts.".to_string() } else { "No switch.".to_string() });
    (switched, message)
}

fn pct(window: &Value) -> String {
    window["pct"].as_f64().map_or("?".to_string(), |p| format!("{:.0}%", p))
}

/// One line per account from `cswap list --json`.
pub fn accounts_text(list: &Value) -> String {
    let accounts = list["accounts"].as_array().cloned().unwrap_or_default();
    if accounts.is_empty() {
        return "cswap has no accounts.".to_string();
    }
    accounts
        .iter()
        .map(|a| {
            let marker = if a["active"] == true { "▶" } else { "•" };
            format!(
                "{} {} {} — 5h {} · 7d {}",
                marker,
                a["number"].as_i64().map_or("?".to_string(), |n| n.to_string()),
                a["email"].as_str().unwrap_or("?"),
                pct(&a["usage"]["fiveHour"]),
                pct(&a["usage"]["sevenDay"]),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn status_text(app: &AppHandle, state: &BridgeState) -> String {
    let mut lines = Vec::new();
    match state.binding() {
        Some(b) => {
            let name = Path::new(&b.project_path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| b.project_path.clone());
            lines.push(format!("Chat: {} (session {})", name, b.session_id.chars().take(8).collect::<String>()));
            if bound_to_codex(&b).await {
                lines.push("Agent: Codex (accounts below are Claude's and don't change Codex)".to_string());
            }
        }
        None => lines.push("Chat: none connected yet".to_string()),
    }
    let (working, queued) = {
        let core = state.core.lock().unwrap();
        (core.working(), core.queued())
    };
    let running = app.state::<LiveSessionState>().is_running().await;
    lines.push(format!(
        "Claude: {}",
        if working {
            "working on your message"
        } else if running {
            "idle"
        } else {
            "not running (starts on your next message)"
        }
    ));
    if queued > 0 {
        lines.push(format!("Waiting: {} message(s)", queued));
    }
    if let Ok(out) = run_cswap(&["list", "--json"]).await {
        if let Ok(list) = serde_json::from_str::<Value>(&out) {
            if let Some(a) = list["accounts"].as_array().and_then(|l| l.iter().find(|a| a["active"] == true)) {
                lines.push(format!(
                    "Account: {} {} — 5h {} · 7d {}",
                    a["number"].as_i64().unwrap_or(0),
                    a["email"].as_str().unwrap_or("?"),
                    pct(&a["usage"]["fiveHour"]),
                    pct(&a["usage"]["sevenDay"]),
                ));
            }
        }
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// Commands for the window

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub mode: TelegramMode,
    pub poll: PollStatus,
    pub binding: Option<Binding>,
    pub working: bool,
    pub queued: usize,
}

#[tauri::command]
pub async fn telegram_bridge_status(state: State<'_, BridgeState>) -> Result<BridgeStatus, String> {
    let (working, queued) = {
        let core = state.core.lock().unwrap();
        (core.working(), core.queued())
    };
    Ok(BridgeStatus {
        mode: state.mode(),
        poll: state.poll.lock().unwrap().clone(),
        binding: state.binding(),
        working,
        queued,
    })
}

/// Changes the mode. The running chat process was started for the old mode
/// (with or without the plugin), so it is let go; the next prompt or Telegram
/// message starts one for the new mode.
#[tauri::command]
pub async fn telegram_set_mode(
    app: AppHandle,
    state: State<'_, BridgeState>,
    mode: TelegramMode,
) -> Result<(), String> {
    if state.mode() == mode {
        return Ok(());
    }
    state.update_config(|c| c.mode = mode);
    *state.core.lock().unwrap() = BridgeCore::new(state.binding().is_some());
    app.state::<LiveSessionState>().clear().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("opcode-bridge-test-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn config_survives_a_restart() {
        let path = temp_dir("config").join("telegram.json");
        assert_eq!(BridgeConfig::load(&path), BridgeConfig::default());
        assert_eq!(BridgeConfig::default().mode, TelegramMode::Bridge);

        let config = BridgeConfig {
            mode: TelegramMode::Bridge,
            binding: Some(Binding {
                project_path: "C:\\work\\app".to_string(),
                session_id: "abc".to_string(),
                model: "opus".to_string(),
                effort: Some("high".to_string()),
                permission_mode: Some("plan".to_string()),
            }),
        };
        config.save(&path).unwrap();
        assert_eq!(BridgeConfig::load(&path), config);

        // A damaged file falls back to the defaults instead of failing.
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(BridgeConfig::load(&path), BridgeConfig::default());
    }

    #[test]
    fn a_new_state_knows_the_saved_chat() {
        let path = temp_dir("state").join("telegram.json");
        BridgeConfig {
            mode: TelegramMode::Bridge,
            binding: Some(Binding {
                project_path: "p".to_string(),
                session_id: "s".to_string(),
                model: "default".to_string(),
                effort: None,
                permission_mode: None,
            }),
        }
        .save(&path)
        .unwrap();
        // After a restart the first message is delivered (resuming the saved
        // session) instead of being refused for lack of a chat.
        let state = BridgeState::new(path);
        let actions = state.core.lock().unwrap().handle(Event::Update {
            msg: Incoming {
                update_id: 1,
                chat_id: 1,
                user_id: 1,
                user: "u".to_string(),
                text: Some("hi".to_string()),
                private: true,
            },
            allowed: true,
        });
        assert!(actions.iter().any(|a| matches!(a, Action::Deliver { .. })));
    }

    #[test]
    fn a_binding_saved_before_permission_modes_still_loads() {
        let path = temp_dir("old-binding").join("telegram.json");
        std::fs::write(
            &path,
            r#"{"mode":"bridge","binding":{"projectPath":"p","sessionId":"s","model":"haiku","effort":null}}"#,
        )
        .unwrap();
        let binding = BridgeConfig::load(&path).binding.unwrap();
        assert_eq!(binding.session_id, "s");
        assert_eq!(binding.permission_mode, None);
    }

    #[test]
    fn token_is_read_from_the_plugin_env_file() {
        assert_eq!(parse_env_token("TELEGRAM_BOT_TOKEN=123:abc\n"), Some("123:abc".to_string()));
        assert_eq!(parse_env_token("OTHER=1\nTELEGRAM_BOT_TOKEN=\"9:x\"\n"), Some("9:x".to_string()));
        assert_eq!(parse_env_token("TELEGRAM_BOT_TOKEN=\n"), None);
        assert_eq!(parse_env_token(""), None);
    }

    #[test]
    fn allowlist_accepts_strings_and_numbers() {
        let dir = temp_dir("access");
        std::fs::write(dir.join("access.json"), r#"{"dmPolicy":"pairing","allowFrom":["1634489210", 42]}"#).unwrap();
        assert_eq!(read_allowlist(&dir), vec!["1634489210".to_string(), "42".to_string()]);
        assert!(read_allowlist(&temp_dir("no-access")).is_empty());
    }

    #[test]
    fn updates_are_parsed() {
        let update = json!({
            "update_id": 10,
            "message": {
                "message_id": 5,
                "from": { "id": 7, "first_name": "Ann", "username": "ann" },
                "chat": { "id": 7, "type": "private" },
                "text": "hello"
            }
        });
        assert_eq!(
            parse_update(&update),
            Some(Incoming {
                update_id: 10,
                chat_id: 7,
                user_id: 7,
                user: "ann".to_string(),
                text: Some("hello".to_string()),
                private: true,
            })
        );

        let photo = json!({
            "update_id": 11,
            "message": { "from": { "id": 7, "first_name": "Ann" }, "chat": { "id": -5, "type": "group" }, "photo": [] }
        });
        let parsed = parse_update(&photo).unwrap();
        assert_eq!(parsed.user, "Ann");
        assert_eq!(parsed.text, None);
        assert!(!parsed.private);

        assert_eq!(parse_update(&json!({ "update_id": 12, "edited_message": {} })), None);
    }

    #[test]
    fn switch_results_are_summarised() {
        assert_eq!(
            switch_summary(r#"{"schemaVersion":1,"switched":true,"message":"Switched to Account-3 (a@b.c)"}"#),
            (true, "Switched to Account-3 (a@b.c)".to_string())
        );
        assert_eq!(
            switch_summary(r#"{"schemaVersion":1,"switched":false,"reason":"already-active","message":"Already on Account-2 (x)"}"#),
            (false, "Already on Account-2 (x)".to_string())
        );
        assert_eq!(
            switch_summary(r#"{"schemaVersion":1,"error":{"message":"no other account"}}"#),
            (false, "no other account".to_string())
        );
        assert!(!switch_summary("not json").0);
    }

    #[test]
    fn accounts_are_listed_with_usage() {
        let list = json!({
            "accounts": [
                { "number": 1, "email": "a@x", "active": false, "usage": { "fiveHour": { "pct": 12.4 }, "sevenDay": { "pct": 50 } } },
                { "number": 2, "email": "b@x", "active": true, "usage": { "fiveHour": { "pct": null } } }
            ]
        });
        assert_eq!(accounts_text(&list), "• 1 a@x — 5h 12% · 7d 50%\n▶ 2 b@x — 5h ? · 7d ?");
        assert_eq!(accounts_text(&json!({ "accounts": [] })), "cswap has no accounts.");
    }

    #[test]
    fn modes_are_stored_in_lowercase() {
        assert_eq!(serde_json::to_string(&TelegramMode::Plugin).unwrap(), "\"plugin\"");
        assert_eq!(serde_json::from_str::<TelegramMode>("\"off\"").unwrap(), TelegramMode::Off);
    }
}
