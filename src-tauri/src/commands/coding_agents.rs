//! Coding agents: which agent CLIs are installed, and which one a chat uses.
//!
//! opclaude ran only Claude Code. It now also runs OpenAI's Codex CLI, and
//! finds both the way Paradev does (`packages/agent-setup/src/agent-binary.ts`
//! and `detect-coding-agent.ts` in ParadevAI/Paradev): the user's own install
//! on PATH wins, then the usual install folders; only `--version` runs to
//! detect an agent, so detecting creates no agent files and spends nothing;
//! and an agent is usable when its version reaches a floor.
//!
//! Which agent a new chat uses is the user's choice in Settings
//! (`agents.json` in the app data folder: `auto`, `claude` or `codex`), or the
//! `OPCLAUDE_AGENT` environment variable, which wins over the setting. `auto`
//! picks Claude Code when it is usable, as opclaude is built around it, and
//! Codex otherwise. A chat that is resumed keeps the agent that started it:
//! its session id is looked up among Codex's saved sessions.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// The agent CLIs opclaude can run.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum AgentId {
    Claude,
    Codex,
}

impl AgentId {
    pub const ALL: [AgentId; 2] = [AgentId::Claude, AgentId::Codex];

    pub fn binary(self) -> &'static str {
        match self {
            AgentId::Claude => "claude",
            AgentId::Codex => "codex",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            AgentId::Claude => "Claude Code",
            AgentId::Codex => "Codex",
        }
    }

    /// The oldest version opclaude runs. Claude Code's is the one Paradev
    /// requires for chat; Codex's is the first with `exec resume --json` and
    /// the `thread.started`/`item.*` events `codex.rs` reads (Paradev's floor
    /// for Codex chat too).
    pub fn min_version(self) -> &'static str {
        match self {
            AgentId::Claude => "2.0.0",
            AgentId::Codex => "0.160.0",
        }
    }

    pub fn parse(value: &str) -> Option<AgentId> {
        match value.trim().to_ascii_lowercase().as_str() {
            "claude" | "claude-code" | "claude_code" | "claudecode" => Some(AgentId::Claude),
            "codex" | "codex-cli" | "openai-codex" => Some(AgentId::Codex),
            _ => None,
        }
    }
}

/// The user's choice of agent for new chats.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentPreference {
    #[default]
    Auto,
    Claude,
    Codex,
}

impl AgentPreference {
    pub fn parse(value: &str) -> Option<AgentPreference> {
        if value.trim().eq_ignore_ascii_case("auto") {
            return Some(AgentPreference::Auto);
        }
        AgentId::parse(value).map(|id| match id {
            AgentId::Claude => AgentPreference::Claude,
            AgentId::Codex => AgentPreference::Codex,
        })
    }

    fn fixed(self) -> Option<AgentId> {
        match self {
            AgentPreference::Auto => None,
            AgentPreference::Claude => Some(AgentId::Claude),
            AgentPreference::Codex => Some(AgentId::Codex),
        }
    }
}

/// What detection found for one agent.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatus {
    pub id: AgentId,
    pub name: String,
    pub installed: bool,
    pub path: Option<String>,
    /// `path`: found on PATH. `standard`: found in a usual install folder.
    pub source: Option<String>,
    pub version: Option<String>,
    pub min_version: String,
    /// Installed, and its version is known and new enough.
    pub usable: bool,
    /// Whether the agent says it is signed in; `None` when it could not tell.
    pub signed_in: Option<bool>,
}

/// Detection results and the agent new chats will use.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AgentsReport {
    pub agents: Vec<AgentStatus>,
    pub preference: AgentPreference,
    /// Set when `OPCLAUDE_AGENT` overrides the saved preference.
    pub env_override: Option<String>,
    /// The agent a new chat starts with, if any is installed.
    pub selected: Option<AgentId>,
}

// ---------------------------------------------------------------------------
// Finding binaries
// ---------------------------------------------------------------------------

/// The file names an agent's binary may have.
fn binary_names(binary: &str, windows: bool) -> Vec<String> {
    if windows {
        // npm puts `.cmd` launchers on PATH; the native installers put `.exe`.
        vec![format!("{}.exe", binary), format!("{}.cmd", binary), format!("{}.com", binary)]
    } else {
        vec![binary.to_string()]
    }
}

/// Usual install folders that may not be on the PATH a GUI app gets (macOS
/// apps started from the Dock get a short PATH).
pub fn standard_dirs(agent: AgentId, home: Option<&Path>, windows: bool) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home {
        if windows {
            if let Ok(appdata) = std::env::var("APPDATA") {
                dirs.push(PathBuf::from(appdata).join("npm"));
            }
            dirs.push(home.join("AppData").join("Roaming").join("npm"));
        }
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".npm-global").join("bin"));
        dirs.push(home.join(".bun").join("bin"));
        dirs.push(home.join(".volta").join("bin"));
        dirs.push(home.join(".yarn").join("bin"));
        dirs.push(home.join("bin"));
        if agent == AgentId::Claude {
            dirs.push(home.join(".claude").join("local"));
        }
        if agent == AgentId::Codex {
            dirs.push(home.join(".codex").join("bin"));
            dirs.push(home.join(".cargo").join("bin"));
        }
        // Every nvm-managed Node, newest first by name.
        let nvm = home.join(".nvm").join("versions").join("node");
        if let Ok(entries) = std::fs::read_dir(&nvm) {
            let mut versions: Vec<PathBuf> = entries.flatten().map(|e| e.path().join("bin")).collect();
            versions.sort();
            versions.reverse();
            dirs.extend(versions);
        }
    }
    if !windows {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/usr/bin"));
    }
    dirs
}

pub fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Finds `binary`: the first match on `path_value` wins, then the first of
/// `extra_dirs`. Returns the path and where it was found.
pub fn resolve_binary(
    binary: &str,
    path_value: &str,
    extra_dirs: &[PathBuf],
    windows: bool,
    is_executable: &dyn Fn(&Path) -> bool,
) -> Option<(PathBuf, &'static str)> {
    let delimiter = if windows { ';' } else { ':' };
    let names = binary_names(binary, windows);
    for dir in path_value.split(delimiter).filter(|d| !d.is_empty()) {
        for name in &names {
            let candidate = Path::new(dir).join(name);
            if is_executable(&candidate) {
                return Some((candidate, "path"));
            }
        }
    }
    for dir in extra_dirs {
        for name in &names {
            let candidate = dir.join(name);
            if is_executable(&candidate) {
                return Some((candidate, "standard"));
            }
        }
    }
    None
}

/// The first `x.y.z` in an agent's `--version` output: `2.1.346 (Claude
/// Code)` and `codex-cli 0.177.3` both read this way.
pub fn parse_version(output: &str) -> Option<String> {
    regex::Regex::new(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?")
        .ok()?
        .find(output)
        .map(|m| m.as_str().to_string())
}

/// Major.minor.patch comparison. A version that can't be read passes.
pub fn meets_min_version(found: &str, minimum: &str) -> bool {
    let parts = |v: &str| -> Option<[u64; 3]> {
        let caps = regex::Regex::new(r"(\d+)\.(\d+)\.(\d+)").ok()?.captures(v)?;
        Some([caps[1].parse().ok()?, caps[2].parse().ok()?, caps[3].parse().ok()?])
    };
    match (parts(found), parts(minimum)) {
        (Some(have), Some(want)) => have >= want,
        _ => true,
    }
}

/// Runs a short command and returns its exit code and stdout; `None` if it
/// could not start or took longer than `timeout`.
fn run_quick(program: &Path, args: &[&str], timeout: Duration) -> Option<(i32, String)> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(program);
    crate::claude_binary::hide_console(&mut cmd);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = program.parent() {
        // npm launchers need their own folder (and so node) on PATH.
        let path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ";" } else { ":" };
        cmd.env("PATH", format!("{}{}{}", dir.display(), sep, path));
    }
    let mut child = cmd.spawn().ok()?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut stdout) = child.stdout.take() {
                    use std::io::Read;
                    let _ = stdout.read_to_string(&mut out);
                }
                return Some((status.code().unwrap_or(-1), out));
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Asks the agent whether it is signed in. Neither check sends a prompt:
/// Whether Claude Code's settings give it credentials of their own: an
/// `apiKeyHelper` script, or a key or cloud provider in the settings' `env`.
/// `claude auth status` reports these as not signed in (Claude Code 2.1.346
/// says `"authMethod": "none"` with an `apiKeyHelper`), though they work.
pub fn claude_settings_sign_in(settings: &serde_json::Value) -> bool {
    let set = |v: &serde_json::Value| v.as_str().map_or(false, |s| !s.trim().is_empty());
    set(&settings["apiKeyHelper"])
        || CLAUDE_ENV_SIGN_IN.iter().any(|k| set(&settings["env"][*k]))
}

/// Environment variables that give Claude Code credentials or another
/// provider without `claude auth login`.
const CLAUDE_ENV_SIGN_IN: [&str; 6] = [
    "ANTHROPIC_API_KEY",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

/// `claude auth status` and `codex login status` exit 0 when signed in and 1
/// when not (read from Claude Code 2.1.346 and codex-cli 0.177.3). An API key
/// in the environment also counts, and for Claude Code credentials its
/// settings provide (see [`claude_settings_sign_in`]).
fn signed_in(agent: AgentId, path: &Path) -> Option<bool> {
    let env_keys: &[&str] = match agent {
        AgentId::Claude => &CLAUDE_ENV_SIGN_IN,
        AgentId::Codex => &["CODEX_API_KEY", "OPENAI_API_KEY"],
    };
    if env_keys.iter().any(|k| std::env::var(k).map_or(false, |v| !v.is_empty())) {
        return Some(true);
    }
    if agent == AgentId::Claude {
        let config = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".claude")));
        let settings = config
            .and_then(|dir| std::fs::read_to_string(dir.join("settings.json")).ok())
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        if settings.as_ref().map_or(false, claude_settings_sign_in) {
            return Some(true);
        }
    }
    let args: &[&str] = match agent {
        AgentId::Claude => &["auth", "status"],
        AgentId::Codex => &["login", "status"],
    };
    match run_quick(path, args, Duration::from_secs(10))? {
        (0, _) => Some(true),
        (1, _) => Some(false),
        _ => None,
    }
}

/// Detects one agent. `custom_path` is a path the user chose (Claude Code's
/// binary setting); it wins when it still exists.
pub fn detect_agent(agent: AgentId, custom_path: Option<&str>) -> AgentStatus {
    let windows = cfg!(windows);
    let home = dirs::home_dir();
    let found = custom_path
        .map(PathBuf::from)
        .filter(|p| is_executable_file(p))
        .map(|p| (p, "custom"))
        .or_else(|| {
            resolve_binary(
                agent.binary(),
                &std::env::var("PATH").unwrap_or_default(),
                &standard_dirs(agent, home.as_deref(), windows),
                windows,
                &is_executable_file,
            )
        });
    let Some((path, source)) = found else {
        return AgentStatus {
            id: agent,
            name: agent.display_name().to_string(),
            installed: false,
            path: None,
            source: None,
            version: None,
            min_version: agent.min_version().to_string(),
            usable: false,
            signed_in: None,
        };
    };
    let version = run_quick(&path, &["--version"], Duration::from_secs(15))
        .filter(|(code, _)| *code == 0)
        .and_then(|(_, out)| parse_version(&out));
    let usable = version.as_deref().map_or(false, |v| meets_min_version(v, agent.min_version()));
    let signed_in = if usable { signed_in(agent, &path) } else { None };
    AgentStatus {
        id: agent,
        name: agent.display_name().to_string(),
        installed: true,
        path: Some(path.to_string_lossy().into_owned()),
        source: Some(source.to_string()),
        version,
        min_version: agent.min_version().to_string(),
        usable,
        signed_in,
    }
}

/// The agent a new chat uses. A fixed choice is kept if that agent is
/// installed at all (a run then reports its own problem). `auto` takes the
/// first usable agent that is not known to be signed out, Claude Code first,
/// then the first usable one, then the first installed one.
pub fn choose_agent(preference: AgentPreference, agents: &[AgentStatus]) -> Option<AgentId> {
    if let Some(id) = preference.fixed() {
        return agents.iter().find(|a| a.id == id && a.installed).map(|a| a.id);
    }
    let ordered = |filter: &dyn Fn(&AgentStatus) -> bool| {
        AgentId::ALL
            .iter()
            .filter_map(|id| agents.iter().find(|a| a.id == *id))
            .find(|a| filter(a))
            .map(|a| a.id)
    };
    ordered(&|a| a.usable && a.signed_in != Some(false))
        .or_else(|| ordered(&|a| a.usable))
        .or_else(|| ordered(&|a| a.installed))
}

// ---------------------------------------------------------------------------
// Saved preference
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Debug, Default, PartialEq)]
struct AgentsConfig {
    #[serde(default)]
    agent: AgentPreference,
}

impl AgentsConfig {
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

pub struct CodingAgentState {
    path: PathBuf,
    preference: Mutex<AgentPreference>,
    /// The last detection, so a new chat doesn't run `--version` each time.
    cache: Mutex<Option<(std::time::Instant, Vec<AgentStatus>)>>,
}

impl CodingAgentState {
    pub fn new(path: PathBuf) -> Self {
        let preference = AgentsConfig::load(&path).agent;
        Self { path, preference: Mutex::new(preference), cache: Mutex::new(None) }
    }
}

const ENV_OVERRIDE: &str = "OPCLAUDE_AGENT";
const CACHE_FOR: Duration = Duration::from_secs(300);

fn env_override() -> Option<(String, AgentPreference)> {
    let value = std::env::var(ENV_OVERRIDE).ok()?;
    AgentPreference::parse(&value).map(|p| (value, p))
}

fn effective_preference(app: &AppHandle) -> AgentPreference {
    if let Some((_, p)) = env_override() {
        return p;
    }
    app.try_state::<CodingAgentState>()
        .map(|s| *s.preference.lock().unwrap())
        .unwrap_or_default()
}

/// Claude Code's binary as the user chose it in Settings, if they did.
fn stored_claude_path(app: &AppHandle) -> Option<String> {
    let db = app.path().app_data_dir().ok()?.join("agents.db");
    let conn = rusqlite::Connection::open(db).ok()?;
    conn.query_row("SELECT value FROM app_settings WHERE key = 'claude_binary_path'", [], |row| {
        row.get::<_, String>(0)
    })
    .ok()
}

fn detect_all(app: &AppHandle, fresh: bool) -> Vec<AgentStatus> {
    let state = app.try_state::<CodingAgentState>();
    if !fresh {
        if let Some(state) = state.as_ref() {
            if let Some((at, agents)) = state.cache.lock().unwrap().as_ref() {
                if at.elapsed() < CACHE_FOR {
                    return agents.clone();
                }
            }
        }
    }
    let claude_custom = stored_claude_path(app);
    let agents: Vec<AgentStatus> = AgentId::ALL
        .iter()
        .map(|id| detect_agent(*id, if *id == AgentId::Claude { claude_custom.as_deref() } else { None }))
        .collect();
    if let Some(state) = state {
        *state.cache.lock().unwrap() = Some((std::time::Instant::now(), agents.clone()));
    }
    agents
}

/// The agent and binary a new chat starts with.
pub fn agent_for_new_chat(app: &AppHandle) -> Result<(AgentId, Option<String>), String> {
    let preference = effective_preference(app);
    // Claude Code chosen outright: run it as before, found the way it always was.
    if preference == AgentPreference::Claude {
        return Ok((AgentId::Claude, None));
    }
    let agents = detect_all(app, false);
    match choose_agent(preference, &agents) {
        Some(id) => Ok((id, agents.iter().find(|a| a.id == id).and_then(|a| a.path.clone()))),
        None => match preference.fixed() {
            Some(id) => Err(format!(
                "{} is chosen in Settings but isn't installed (no `{}` on PATH).",
                id.display_name(),
                id.binary()
            )),
            None => Err("No coding agent found. Install Claude Code (`claude`) or Codex (`codex`) and make sure it is on your PATH.".to_string()),
        },
    }
}

/// The path of the detected binary for `agent`.
pub fn binary_for(app: &AppHandle, agent: AgentId) -> Result<String, String> {
    detect_all(app, false)
        .into_iter()
        .find(|a| a.id == agent)
        .and_then(|a| a.path)
        .ok_or_else(|| format!("{} isn't installed (no `{}` on PATH).", agent.display_name(), agent.binary()))
}

/// The folder Codex keeps its data in: `$CODEX_HOME`, or `~/.codex`.
pub fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| dirs::home_dir().map(|h| h.join(".codex")))
}

/// Whether Codex saved a session with this id. Codex writes each session to
/// `sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl` under its home.
pub fn is_codex_session(codex_home: &Path, session_id: &str) -> bool {
    if session_id.is_empty() || !session_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return false;
    }
    let suffix = format!("-{}.jsonl", session_id);
    walkdir::WalkDir::new(codex_home.join("sessions"))
        .max_depth(4)
        .into_iter()
        .flatten()
        .any(|e| e.file_type().is_file() && e.file_name().to_string_lossy().ends_with(&suffix))
}

/// The agent a chat being resumed belongs to.
pub fn agent_for_session(session_id: &str) -> AgentId {
    match codex_home() {
        Some(home) if is_codex_session(&home, session_id) => AgentId::Codex,
        _ => AgentId::Claude,
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn report(app: &AppHandle, fresh: bool) -> AgentsReport {
    let agents = detect_all(app, fresh);
    let saved = app.try_state::<CodingAgentState>().map(|s| *s.preference.lock().unwrap()).unwrap_or_default();
    let env = env_override();
    let selected = choose_agent(env.as_ref().map_or(saved, |(_, p)| *p), &agents);
    AgentsReport { agents, preference: saved, env_override: env.map(|(v, _)| v), selected }
}

/// Detects the installed agents (again, when `refresh` is set).
#[tauri::command]
pub async fn detect_coding_agents(app: AppHandle, refresh: Option<bool>) -> Result<AgentsReport, String> {
    tauri::async_runtime::spawn_blocking(move || report(&app, refresh.unwrap_or(false)))
        .await
        .map_err(|e| e.to_string())
}

/// Saves which agent new chats use: `auto`, `claude` or `codex`.
#[tauri::command]
pub async fn set_coding_agent(app: AppHandle, agent: String) -> Result<AgentsReport, String> {
    let preference = AgentPreference::parse(&agent).ok_or_else(|| format!("Unknown coding agent: {}", agent))?;
    let state = app.state::<CodingAgentState>();
    AgentsConfig { agent: preference }
        .save(&state.path)
        .map_err(|e| format!("Could not save the coding agent setting: {}", e))?;
    *state.preference.lock().unwrap() = preference;
    tauri::async_runtime::spawn_blocking(move || report(&app, false))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn status(id: AgentId, installed: bool, usable: bool, signed_in: Option<bool>) -> AgentStatus {
        AgentStatus {
            id,
            name: id.display_name().to_string(),
            installed,
            path: installed.then(|| format!("/bin/{}", id.binary())),
            source: installed.then(|| "path".to_string()),
            version: usable.then(|| "9.9.9".to_string()),
            min_version: id.min_version().to_string(),
            usable,
            signed_in,
        }
    }

    fn exec_set(paths: &[&str]) -> impl Fn(&Path) -> bool {
        let set: HashSet<PathBuf> = paths.iter().map(PathBuf::from).collect();
        move |p: &Path| set.contains(p)
    }

    #[test]
    fn path_wins_over_standard_dirs() {
        let exec = exec_set(&["/usr/bin/codex", "/home/u/.local/bin/codex"]);
        let found = resolve_binary("codex", "/nope:/usr/bin", &[PathBuf::from("/home/u/.local/bin")], false, &exec);
        assert_eq!(found, Some((PathBuf::from("/usr/bin/codex"), "path")));
    }

    #[test]
    fn claude_settings_can_sign_in() {
        assert!(claude_settings_sign_in(&serde_json::json!({ "apiKeyHelper": "cat ~/.key" })));
        assert!(claude_settings_sign_in(&serde_json::json!({ "env": { "CLAUDE_CODE_USE_BEDROCK": "1" } })));
        assert!(!claude_settings_sign_in(&serde_json::json!({ "apiKeyHelper": "", "env": { "OTHER": "x" } })));
        assert!(!claude_settings_sign_in(&serde_json::json!({})));
    }

    #[test]
    fn standard_dirs_are_the_fallback() {
        let exec = exec_set(&["/home/u/.local/bin/claude"]);
        let found = resolve_binary("claude", "/usr/bin::/bin", &[PathBuf::from("/home/u/.local/bin")], false, &exec);
        assert_eq!(found, Some((PathBuf::from("/home/u/.local/bin/claude"), "standard")));
        assert_eq!(resolve_binary("codex", "/usr/bin", &[], false, &exec), None);
    }

    #[test]
    fn windows_finds_exe_and_cmd_launchers() {
        let exec = exec_set(&["C:\\npm/codex.cmd"]);
        let found = resolve_binary("codex", "C:\\npm;C:\\other", &[], true, &exec);
        assert_eq!(found, Some((PathBuf::from("C:\\npm/codex.cmd"), "path")));
    }

    #[test]
    fn reads_versions_from_both_agents() {
        assert_eq!(parse_version("2.1.346 (Claude Code)\n").as_deref(), Some("2.1.346"));
        assert_eq!(parse_version("codex-cli 0.177.3\n").as_deref(), Some("0.177.3"));
        assert_eq!(parse_version("codex-cli 0.200.0-alpha.2").as_deref(), Some("0.200.0-alpha.2"));
        assert_eq!(parse_version("no version here"), None);
    }

    #[test]
    fn version_floor() {
        assert!(meets_min_version("0.177.3", "0.160.0"));
        assert!(meets_min_version("0.160.0", "0.160.0"));
        assert!(!meets_min_version("0.99.9", "0.160.0"));
        assert!(!meets_min_version("1.9.0", "2.0.0"));
        assert!(meets_min_version("garbage", "2.0.0"));
    }

    #[test]
    fn auto_prefers_claude_then_codex() {
        let both = [status(AgentId::Claude, true, true, Some(true)), status(AgentId::Codex, true, true, Some(true))];
        assert_eq!(choose_agent(AgentPreference::Auto, &both), Some(AgentId::Claude));

        let codex_only = [status(AgentId::Claude, false, false, None), status(AgentId::Codex, true, true, None)];
        assert_eq!(choose_agent(AgentPreference::Auto, &codex_only), Some(AgentId::Codex));

        let none = [status(AgentId::Claude, false, false, None), status(AgentId::Codex, false, false, None)];
        assert_eq!(choose_agent(AgentPreference::Auto, &none), None);
    }

    #[test]
    fn auto_skips_a_signed_out_agent_when_another_is_ready() {
        let agents = [status(AgentId::Claude, true, true, Some(false)), status(AgentId::Codex, true, true, Some(true))];
        assert_eq!(choose_agent(AgentPreference::Auto, &agents), Some(AgentId::Codex));
        // Both signed out: still pick one, so its own sign-in message shows.
        let agents = [status(AgentId::Claude, true, true, Some(false)), status(AgentId::Codex, true, true, Some(false))];
        assert_eq!(choose_agent(AgentPreference::Auto, &agents), Some(AgentId::Claude));
    }

    #[test]
    fn auto_falls_back_to_an_old_install() {
        let agents = [status(AgentId::Claude, false, false, None), status(AgentId::Codex, true, false, None)];
        assert_eq!(choose_agent(AgentPreference::Auto, &agents), Some(AgentId::Codex));
    }

    #[test]
    fn a_fixed_choice_is_kept_only_if_installed() {
        let both = [status(AgentId::Claude, true, true, Some(true)), status(AgentId::Codex, true, false, None)];
        assert_eq!(choose_agent(AgentPreference::Codex, &both), Some(AgentId::Codex));
        let claude_only = [status(AgentId::Claude, true, true, Some(true)), status(AgentId::Codex, false, false, None)];
        assert_eq!(choose_agent(AgentPreference::Codex, &claude_only), None);
    }

    #[test]
    fn preference_names() {
        assert_eq!(AgentPreference::parse("AUTO"), Some(AgentPreference::Auto));
        assert_eq!(AgentPreference::parse("claude-code"), Some(AgentPreference::Claude));
        assert_eq!(AgentPreference::parse(" codex "), Some(AgentPreference::Codex));
        assert_eq!(AgentPreference::parse("gemini"), None);
        assert_eq!(serde_json::to_string(&AgentPreference::Codex).unwrap(), "\"codex\"");
    }

    #[test]
    fn preference_is_saved() {
        let dir = std::env::temp_dir().join(format!("opclaude-agents-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("agents.json");
        assert_eq!(AgentsConfig::load(&path).agent, AgentPreference::Auto);
        AgentsConfig { agent: AgentPreference::Codex }.save(&path).unwrap();
        assert_eq!(AgentsConfig::load(&path).agent, AgentPreference::Codex);
        assert_eq!(*CodingAgentState::new(path).preference.lock().unwrap(), AgentPreference::Codex);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_codex_sessions_by_id() {
        let home = std::env::temp_dir().join(format!("opclaude-codex-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let day = home.join("sessions").join("2026").join("12").join("12");
        std::fs::create_dir_all(&day).unwrap();
        let id = "019b1c2d-3e4f-7a8b-9c0d-1e2f3a4b5c6d";
        std::fs::write(day.join(format!("rollout-2026-12-12T16-00-00-{}.jsonl", id)), "{}").unwrap();
        assert!(is_codex_session(&home, id));
        assert!(!is_codex_session(&home, "6f1e2d3c-0000-4000-8000-000000000000"));
        assert!(!is_codex_session(&home, "../etc"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn detects_real_binaries_on_path() {
        // A fake agent on a temporary PATH dir, found and versioned for real.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("opclaude-fake-agent-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let bin = dir.join("codex");
            std::fs::write(&bin, "#!/bin/sh\necho 'codex-cli 0.177.3'\n").unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            let found = resolve_binary("codex", &dir.to_string_lossy(), &[], false, &is_executable_file).unwrap();
            let (code, out) = run_quick(&found.0, &["--version"], Duration::from_secs(5)).unwrap();
            assert_eq!(code, 0);
            assert_eq!(parse_version(&out).as_deref(), Some("0.177.3"));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Detects the agents installed on this machine; prints what it found.
    /// Run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn installed_agents() {
        for id in AgentId::ALL {
            let status = detect_agent(id, None);
            println!("{:?}", status);
            if status.installed {
                assert!(status.path.is_some());
                assert!(status.version.is_some(), "{} --version gave no version", id.binary());
            }
        }
    }
}
