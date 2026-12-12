//! Codex chats in the sidebar and their history.
//!
//! Codex saves each thread as `sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl`
//! under its home (`$CODEX_HOME` or `~/.codex`). The first line is a
//! `session_meta` record with the thread's id, folder (`cwd`) and start time;
//! the conversation follows as `response_item` records (`message`,
//! `reasoning`, `function_call`, `function_call_output`, `custom_tool_call`,
//! `custom_tool_call_output`). Read from files codex-cli 0.177.3 wrote.
//!
//! [`list_sessions`] finds the threads, so the sidebar lists them under their
//! project beside Claude Code chats, and [`load_history`] turns a thread into
//! the stream-json messages the chat window shows for a Claude Code session.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

/// One saved Codex thread.
#[derive(Debug, Clone, PartialEq)]
pub struct CodexSession {
    pub id: String,
    pub cwd: String,
    pub path: PathBuf,
    /// Unix seconds: the thread's start, or the file's time.
    pub created_at: u64,
    /// Unix seconds the file last changed.
    pub modified_at: u64,
    pub first_message: Option<String>,
    pub message_timestamp: Option<String>,
}

/// Lines read from a file to find its first prompt; rollouts open with long
/// instructions, but the prompt comes within the first few dozen lines.
const FIRST_MESSAGE_SCAN: usize = 200;

fn unix_secs(t: std::io::Result<std::time::SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// A user message Codex added itself (its environment and instructions
/// blocks), not one the user typed.
fn is_injected(text: &str) -> bool {
    let t = text.trim_start();
    ["<environment_context>", "<user_instructions>", "<skills_instructions>", "<permissions", "# AGENTS.md", "<INSTRUCTIONS>"]
        .iter()
        .any(|p| t.starts_with(p))
}

/// The text of a `message` item's content blocks.
fn message_text(payload: &Value) -> String {
    payload["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// A prompt the user typed: a `user` message that Codex didn't add.
fn typed_prompt(record: &Value) -> Option<String> {
    let p = &record["payload"];
    if record["type"] != "response_item" || p["type"] != "message" || p["role"] != "user" {
        return None;
    }
    let text = message_text(p);
    (!text.trim().is_empty() && !is_injected(&text)).then_some(text)
}

/// Reads a rollout's `session_meta` and first prompt.
pub fn read_session(path: &Path) -> Option<CodexSession> {
    let file = std::fs::File::open(path).ok()?;
    let mut lines = BufReader::new(file).lines();
    let meta: Value = serde_json::from_str(&lines.next()?.ok()?).ok()?;
    if meta["type"] != "session_meta" {
        return None;
    }
    let payload = &meta["payload"];
    let id = payload["id"].as_str()?.to_string();
    let cwd = payload["cwd"].as_str()?.to_string();
    let mut first_message = None;
    let mut message_timestamp = None;
    for line in lines.take(FIRST_MESSAGE_SCAN).flatten() {
        let Ok(record) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(text) = typed_prompt(&record) {
            first_message = Some(text);
            message_timestamp = record["timestamp"].as_str().map(String::from);
            break;
        }
    }
    let meta_data = std::fs::metadata(path).ok();
    let modified_at = meta_data.as_ref().map_or(0, |m| unix_secs(m.modified()));
    let created_at = payload["timestamp"]
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp().max(0) as u64)
        .unwrap_or_else(|| meta_data.as_ref().map_or(0, |m| unix_secs(m.created().or_else(|_| m.modified()))));
    Some(CodexSession {
        id,
        cwd,
        path: path.to_path_buf(),
        created_at,
        modified_at,
        first_message,
        message_timestamp,
    })
}

/// Every saved thread under `codex_home`. A thread Codex rewrote under a new
/// file keeps one entry: the newest file.
pub fn list_sessions(codex_home: &Path) -> Vec<CodexSession> {
    let mut by_id: std::collections::HashMap<String, CodexSession> = std::collections::HashMap::new();
    for entry in walkdir::WalkDir::new(codex_home.join("sessions")).max_depth(4).into_iter().flatten() {
        let name = entry.file_name().to_string_lossy();
        if !entry.file_type().is_file() || !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
            continue;
        }
        if let Some(session) = read_session(entry.path()) {
            match by_id.get(&session.id) {
                Some(old) if old.modified_at >= session.modified_at => {}
                _ => {
                    by_id.insert(session.id.clone(), session);
                }
            }
        }
    }
    let mut sessions: Vec<CodexSession> = by_id.into_values().collect();
    sessions.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    sessions
}

/// Whether two folder paths are the same folder, ignoring a trailing slash.
pub fn same_folder(a: &str, b: &str) -> bool {
    let trim = |p: &str| p.trim_end_matches(['/', '\\']).to_string();
    let (a, b) = (trim(a), trim(b));
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

/// The saved thread with this id.
pub fn find_session(codex_home: &Path, session_id: &str) -> Option<CodexSession> {
    if !super::coding_agents::is_codex_session(codex_home, session_id) {
        return None;
    }
    list_sessions(codex_home).into_iter().find(|s| s.id == session_id)
}

/// A command's text from a `function_call`'s arguments: `exec_command`
/// takes `cmd`, the older `shell` tool a `command` list.
fn command_text(args: &Value) -> Option<String> {
    if let Some(cmd) = args["cmd"].as_str() {
        return Some(cmd.to_string());
    }
    match &args["command"] {
        Value::String(s) => Some(super::codex::shell_command(s)),
        // `["bash", "-lc", "ls -la"]`: the last part is the command itself.
        Value::Array(parts) => {
            let parts: Vec<&str> = parts.iter().filter_map(|p| p.as_str()).collect();
            match parts.as_slice() {
                [shell, flag, command] if shell.ends_with("sh") && flag.starts_with('-') && flag.ends_with('c') => {
                    Some(command.to_string())
                }
                _ => Some(parts.join(" ")),
            }
        }
        _ => None,
    }
}

/// A tool's output without the header `exec_command` puts before it.
fn tool_output(output: &Value) -> String {
    let text = match output {
        Value::String(s) => s.clone(),
        Value::Object(_) => output["content"].as_str().map(String::from).unwrap_or_else(|| output.to_string()),
        other => other.to_string(),
    };
    match text.find("\nOutput:\n") {
        Some(i) if text.starts_with("Chunk ID:") || text.starts_with("Exit code:") => text[i + "\nOutput:\n".len()..].to_string(),
        _ => text,
    }
}

/// Whether `exec_command` output reports a non-zero exit.
fn exited_with_error(text: &str) -> bool {
    text.lines()
        .take(6)
        .filter_map(|l| l.strip_prefix("Process exited with code "))
        .any(|code| code.trim() != "0")
}

/// A saved thread as stream-json messages, as `load_session_history` gives
/// a Claude Code session.
pub fn load_history(path: &Path) -> Result<Vec<Value>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Failed to open Codex session: {}", e))?;
    let mut messages = Vec::new();
    let mut session_id = Value::Null;
    let mut model: Option<String> = None;
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(record) = serde_json::from_str::<Value>(&line) else { continue };
        let p = &record["payload"];
        let timestamp = record["timestamp"].clone();
        match record["type"].as_str().unwrap_or("") {
            "session_meta" => {
                session_id = p["id"].clone();
                messages.push(json!({
                    "type": "system",
                    "subtype": "init",
                    "session_id": session_id,
                    "cwd": p["cwd"],
                    "model": "codex",
                    "tools": [],
                    "agent": "codex",
                    "timestamp": timestamp,
                }));
            }
            "turn_context" => {
                if let (Some(m), None) = (p["model"].as_str(), model.as_ref()) {
                    model = Some(m.to_string());
                    if let Some(init) = messages.first_mut() {
                        init["model"] = json!(m);
                    }
                }
            }
            "response_item" => {
                let message = |role: &str, content: Value| {
                    json!({
                        "type": role,
                        "message": { "role": role, "content": [content] },
                        "session_id": session_id,
                        "timestamp": timestamp,
                    })
                };
                match p["type"].as_str().unwrap_or("") {
                    "message" if p["role"] == "user" => {
                        if let Some(text) = typed_prompt(&record) {
                            messages.push(message("user", json!({ "type": "text", "text": text })));
                        }
                    }
                    "message" if p["role"] == "assistant" => {
                        let text = message_text(p);
                        if !text.is_empty() {
                            messages.push(message("assistant", json!({ "type": "text", "text": text })));
                        }
                    }
                    "reasoning" => {
                        let text: Vec<&str> = p["summary"]
                            .as_array()
                            .map(|s| s.iter().filter_map(|b| b["text"].as_str()).collect())
                            .unwrap_or_default();
                        if !text.is_empty() {
                            messages.push(message("assistant", json!({ "type": "thinking", "thinking": text.join("\n") })));
                        }
                    }
                    "function_call" => {
                        let name = p["name"].as_str().unwrap_or("tool");
                        let args: Value = p["arguments"]
                            .as_str()
                            .and_then(|a| serde_json::from_str(a).ok())
                            .unwrap_or_else(|| p["arguments"].clone());
                        let (tool, input) = match (name, command_text(&args)) {
                            ("exec_command" | "shell" | "shell_command" | "local_shell", Some(cmd)) => ("Bash".to_string(), json!({ "command": cmd })),
                            _ => (name.to_string(), args),
                        };
                        messages.push(message(
                            "assistant",
                            json!({ "type": "tool_use", "id": p["call_id"], "name": tool, "input": input }),
                        ));
                    }
                    "custom_tool_call" => {
                        messages.push(message(
                            "assistant",
                            json!({ "type": "tool_use", "id": p["call_id"], "name": p["name"], "input": { "input": p["input"] } }),
                        ));
                    }
                    "function_call_output" | "custom_tool_call_output" => {
                        let raw = match &p["output"] {
                            Value::String(s) => s.clone(),
                            other => other["content"].as_str().map(String::from).unwrap_or_default(),
                        };
                        messages.push(message(
                            "user",
                            json!({
                                "type": "tool_result",
                                "tool_use_id": p["call_id"],
                                "content": tool_output(&p["output"]),
                                "is_error": exited_with_error(&raw),
                            }),
                        ));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rollout shaped like the one codex-cli 0.177.3 wrote for a thread with
    /// two prompts, the second of which ran `ls` (trimmed to what is read).
    fn sample(id: &str, cwd: &str) -> String {
        [
            json!({"timestamp":"2026-12-12T16:16:59.245Z","type":"session_meta","payload":{"id":id,"session_id":id,"timestamp":"2026-12-12T16:16:59.245Z","cwd":cwd,"originator":"codex_exec"}}),
            json!({"timestamp":"2026-12-12T16:16:59.300Z","type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"<skills_instructions>..."}]}}),
            json!({"timestamp":"2026-12-12T16:16:59.301Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>\n  <cwd>/tmp/proj</cwd>\n</environment_context>"}]}}),
            json!({"timestamp":"2026-12-12T16:16:59.302Z","type":"turn_context","payload":{"cwd":cwd,"model":"gpt-5.5"}}),
            json!({"timestamp":"2026-12-12T16:16:59.310Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"say hello"}]}}),
            json!({"timestamp":"2026-12-12T16:16:59.400Z","type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Greeting"}]}}),
            json!({"timestamp":"2026-12-12T16:16:59.500Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Hello from the mock model."}]}}),
            json!({"timestamp":"2026-12-12T16:17:06.000Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"list the files"}]}}),
            json!({"timestamp":"2026-12-12T16:17:06.100Z","type":"response_item","payload":{"type":"function_call","name":"exec_command","arguments":"{\"cmd\": \"ls\"}","call_id":"call_1"}}),
            json!({"timestamp":"2026-12-12T16:17:06.200Z","type":"response_item","payload":{"type":"function_call_output","call_id":"call_1","output":"Chunk ID: b802c6\nWall time: 0.0000 seconds\nProcess exited with code 0\nOriginal token count: 2\nOutput:\na.txt\n"}}),
            json!({"timestamp":"2026-12-12T16:17:06.300Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done: I listed the files."}]}}),
            json!({"timestamp":"2026-12-12T16:17:06.400Z","type":"event_msg","payload":{"type":"task_complete"}}),
        ]
        .iter()
        .map(|v| v.to_string() + "\n")
        .collect()
    }

    fn temp_home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("opclaude-codex-hist-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("sessions/2026/12/12")).unwrap();
        home
    }

    fn write(home: &Path, id: &str, cwd: &str, stamp: &str) -> PathBuf {
        let path = home.join("sessions/2026/12/12").join(format!("rollout-2026-12-12T{}-{}.jsonl", stamp, id));
        std::fs::write(&path, sample(id, cwd)).unwrap();
        path
    }

    #[test]
    fn lists_threads_with_their_folder_and_first_prompt() {
        let home = temp_home("list");
        write(&home, "01a26b0b-1963-7253-b56d-0f1a03821e27", "/work/app", "16-16-59");
        write(&home, "01a26b0b-8d31-7782-b6ad-9280ffc4207e", "/work/other", "16-17-28");
        std::fs::write(home.join("sessions/2026/12/12/notes.txt"), "x").unwrap();
        let sessions = list_sessions(&home);
        assert_eq!(sessions.len(), 2);
        let app = sessions.iter().find(|s| s.cwd == "/work/app").unwrap();
        assert_eq!(app.id, "01a26b0b-1963-7253-b56d-0f1a03821e27");
        assert_eq!(app.first_message.as_deref(), Some("say hello"));
        assert_eq!(app.message_timestamp.as_deref(), Some("2026-12-12T16:16:59.310Z"));
        assert_eq!(app.created_at, 1797092219);
        assert!(find_session(&home, &app.id).is_some());
        assert!(find_session(&home, "6f1e2d3c-0000-4000-8000-000000000000").is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_rewritten_thread_is_listed_once() {
        let home = temp_home("dupe");
        write(&home, "01a26b0b-1963-7253-b56d-0f1a03821e27", "/work/app", "16-16-59");
        write(&home, "01a26b0b-1963-7253-b56d-0f1a03821e27", "/work/app", "16-30-00");
        assert_eq!(list_sessions(&home).len(), 1);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn history_reads_as_stream_json() {
        let home = temp_home("load");
        let path = write(&home, "01a26b0b-1963-7253-b56d-0f1a03821e27", "/work/app", "16-16-59");
        let m = load_history(&path).unwrap();
        let kinds: Vec<String> = m
            .iter()
            .map(|x| format!("{}:{}", x["type"].as_str().unwrap(), x["message"]["content"][0]["type"].as_str().unwrap_or(x["subtype"].as_str().unwrap_or(""))))
            .collect();
        assert_eq!(
            kinds,
            ["system:init", "user:text", "assistant:thinking", "assistant:text", "user:text", "assistant:tool_use", "user:tool_result", "assistant:text"]
        );
        assert_eq!(m[0]["session_id"], "01a26b0b-1963-7253-b56d-0f1a03821e27");
        assert_eq!(m[0]["cwd"], "/work/app");
        assert_eq!(m[0]["model"], "gpt-5.5");
        assert_eq!(m[1]["message"]["content"][0]["text"], "say hello");
        assert_eq!(m[5]["message"]["content"][0]["name"], "Bash");
        assert_eq!(m[5]["message"]["content"][0]["input"]["command"], "ls");
        assert_eq!(m[6]["message"]["content"][0]["tool_use_id"], "call_1");
        assert_eq!(m[6]["message"]["content"][0]["content"], "a.txt\n");
        assert_eq!(m[6]["message"]["content"][0]["is_error"], false);
        assert_eq!(m[7]["session_id"], "01a26b0b-1963-7253-b56d-0f1a03821e27");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn failed_commands_and_old_shell_calls() {
        assert!(exited_with_error("Chunk ID: x\nProcess exited with code 2\nOutput:\nboom"));
        assert!(!exited_with_error("Process exited with code 0\nOutput:\n"));
        assert_eq!(command_text(&json!({"command": ["bash", "-lc", "ls"]})).as_deref(), Some("ls"));
        assert_eq!(command_text(&json!({"command": ["git", "status"]})).as_deref(), Some("git status"));
        assert_eq!(tool_output(&json!("plain output")), "plain output");
    }

    /// Reads the threads that a real Codex saved under `$CODEX_HOME`.
    /// Run with `cargo test -- --ignored real_rollouts --nocapture`.
    #[test]
    #[ignore]
    fn real_rollouts() {
        let home = crate::commands::coding_agents::codex_home().expect("CODEX_HOME");
        let sessions = list_sessions(&home);
        assert!(!sessions.is_empty(), "no Codex threads under {:?}", home);
        for s in &sessions {
            let m = load_history(&s.path).unwrap();
            println!("{} {} {:?}: {} messages", s.id, s.cwd, s.first_message, m.len());
            for x in &m {
                println!("  {}", x);
            }
            assert_eq!(m[0]["subtype"], "init");
            assert!(s.first_message.is_some());
            assert!(m.iter().any(|x| x["type"] == "assistant"));
        }
    }

    #[test]
    fn folders_compare_without_trailing_slashes() {
        assert!(same_folder("/work/app/", "/work/app"));
        assert!(!same_folder("/work/app", "/work/apps"));
    }
}
