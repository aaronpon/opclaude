//! Remote Control: one `claude remote-control` server per project.
//!
//! opcode runs each prompt as a separate `claude -p` process, which Remote
//! Control cannot attach to. Instead this starts Claude Code's Remote Control
//! server (`claude remote-control --name <project>`, Claude Code 2.1.336) in
//! the project folder and keeps it running until it is stopped or opcode
//! exits. claude.ai/code and the Claude mobile app then list the project and
//! can work in it. The server uses the default Claude login, so it runs on
//! whichever account cswap has active when it starts.

use serde::Serialize;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use tauri::{AppHandle, State};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::claude_binary::find_claude_binary;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteControlInfo {
    pub project_path: String,
    pub name: String,
    pub started_at: String,
    /// claude.ai link the server printed, once it has printed one
    pub url: Option<String>,
    /// Last line the server printed, for showing what it is doing
    pub last_line: Option<String>,
    pub running: bool,
}

struct Server {
    child: Child,
    info: Arc<Mutex<RemoteControlInfo>>,
}

#[derive(Default)]
pub struct RemoteControlState(Mutex<HashMap<String, Server>>);

fn project_name(path: &str) -> String {
    path.split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .last()
        .unwrap_or("project")
        .to_string()
}

/// Strips terminal colour codes so the output reads as plain text.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(&n) = chars.peek() {
                    chars.next();
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out.trim().to_string()
}

fn find_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let url: String = line[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != ')' && *c != '"')
        .collect();
    url.contains("claude").then_some(url)
}

fn watch_output<R>(reader: R, info: Arc<Mutex<RemoteControlInfo>>)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(raw)) = lines.next_line().await {
            let line = plain(&raw);
            if line.is_empty() {
                continue;
            }
            let mut info = info.lock().await;
            if info.url.is_none() {
                info.url = find_url(&line);
            }
            info.last_line = Some(line);
        }
    });
}

async fn snapshot(servers: &mut HashMap<String, Server>) -> Vec<RemoteControlInfo> {
    let mut list = Vec::new();
    for server in servers.values_mut() {
        let running = matches!(server.child.try_wait(), Ok(None));
        let mut info = server.info.lock().await;
        info.running = running;
        list.push(info.clone());
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

/// Starts Remote Control for a project. Starting it again while it runs does nothing.
#[tauri::command]
pub async fn start_remote_control(
    app: AppHandle,
    state: State<'_, RemoteControlState>,
    project_path: String,
) -> Result<Vec<RemoteControlInfo>, String> {
    let mut servers = state.0.lock().await;
    if let Some(server) = servers.get_mut(&project_path) {
        if matches!(server.child.try_wait(), Ok(None)) {
            return Ok(snapshot(&mut servers).await);
        }
        servers.remove(&project_path);
    }

    let claude_path = find_claude_binary(&app)?;
    let name = project_name(&project_path);
    let mut cmd = Command::new(&claude_path);
    cmd.args(["remote-control", "--name", &name])
        .current_dir(&project_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Claude Code 2.1.337 ignores "Enabled by default" (claudeInChromeDefaultEnabled)
    // in a remote session: it connects Claude in Chrome at start-up only with
    // --chrome or with CLAUDE_CODE_ENABLE_CFC=1 in the environment it starts
    // with. The server passes its environment on to the sessions it starts.
    // A change to the browser setting applies from the server's next start.
    if super::browser::enabled(&app) {
        cmd.env("CLAUDE_CODE_ENABLE_CFC", "1");
    }
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start Remote Control: {}", e))?;

    let info = Arc::new(Mutex::new(RemoteControlInfo {
        project_path: project_path.clone(),
        name,
        started_at: chrono::Utc::now().to_rfc3339(),
        url: None,
        last_line: None,
        running: true,
    }));
    if let Some(out) = child.stdout.take() {
        watch_output(out, info.clone());
    }
    if let Some(err) = child.stderr.take() {
        watch_output(err, info.clone());
    }
    servers.insert(project_path, Server { child, info });
    Ok(snapshot(&mut servers).await)
}

/// Stops Remote Control for a project, including the sessions it started.
#[tauri::command]
pub async fn stop_remote_control(
    state: State<'_, RemoteControlState>,
    project_path: String,
) -> Result<Vec<RemoteControlInfo>, String> {
    let mut servers = state.0.lock().await;
    if let Some(mut server) = servers.remove(&project_path) {
        #[cfg(windows)]
        if let Some(pid) = server.child.id() {
            // The server runs its sessions as child processes; end them too,
            // but not the jobs their tools started.
            crate::process::session_tree::end_session_tree(pid);
        }
        let _ = server.child.kill().await;
    }
    Ok(snapshot(&mut servers).await)
}

/// Every Remote Control server opcode started, and whether each is still running.
#[tauri::command]
pub async fn remote_control_status(
    state: State<'_, RemoteControlState>,
) -> Result<Vec<RemoteControlInfo>, String> {
    let mut servers = state.0.lock().await;
    Ok(snapshot(&mut servers).await)
}

/// Ends every Remote Control server when opcode exits. On Windows a child
/// process outlives its parent, so without this the servers would keep
/// running with no window to stop them from.
pub fn stop_all_on_exit(state: &RemoteControlState) {
    let mut servers = state.0.blocking_lock();
    for (_, mut server) in servers.drain() {
        #[cfg(windows)]
        if let Some(pid) = server.child.id() {
            crate::process::session_tree::end_session_tree(pid);
        }
        let _ = server.child.start_kill();
    }
}
