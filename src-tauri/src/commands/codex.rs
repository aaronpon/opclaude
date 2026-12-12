//! Running Codex for a chat.
//!
//! A Codex turn is one `codex exec --json` process (`codex exec resume <id>
//! --json` for a chat that already has a thread). Its stdout is JSON lines of
//! `thread.started`, `turn.*` and `item.*` events (read from
//! `codex-rs/exec/src/exec_events.rs` in openai/codex, and checked against
//! codex-cli 0.177.3). The chat window reads Claude Code's stream-json, so
//! [`CodexTranslator`] turns each Codex event into the stream-json lines the
//! window already shows: the thread id becomes the session id, an agent
//! message becomes assistant text, a command becomes a `Bash` tool call with
//! its result, and the end of the turn becomes a `result`.

use serde_json::{json, Value};
use std::collections::HashSet;

/// Permission modes the prompt box offers, as Codex flags. Codex has no
/// "ask" mode in `exec`, so the modes map onto its sandbox: `plan` can only
/// read, `acceptEdits` and `auto` can write in the project, and
/// `bypassPermissions` (opclaude's default) runs without the sandbox, as
/// Claude Code's `--dangerously-skip-permissions` does.
pub fn permission_args(permission_mode: Option<&str>, resume: bool) -> Vec<String> {
    let sandbox = match permission_mode {
        Some("plan") => "read-only",
        Some("acceptEdits") | Some("auto") => "workspace-write",
        _ => return vec!["--dangerously-bypass-approvals-and-sandbox".to_string()],
    };
    if resume {
        // `exec resume` takes no `--sandbox`; the config key does the same.
        vec!["-c".to_string(), format!("sandbox_mode=\"{}\"", sandbox)]
    } else {
        vec!["--sandbox".to_string(), sandbox.to_string()]
    }
}

/// Claude Code's effort levels as Codex's `model_reasoning_effort`.
pub fn effort_args(effort: Option<&str>) -> Vec<String> {
    let level = match effort.map(str::trim) {
        Some("low") => "low",
        Some("medium") => "medium",
        Some("high") => "high",
        Some("xhigh") | Some("max") => "xhigh",
        _ => return vec![],
    };
    vec!["-c".to_string(), format!("model_reasoning_effort=\"{}\"", level)]
}

/// The model picker lists Claude models, which Codex can't run, so only a
/// model that isn't a Claude one is passed on; otherwise Codex uses the model
/// in its own `config.toml`.
pub fn model_args(model: &str) -> Vec<String> {
    let m = model.trim();
    let claude = m.is_empty()
        || m == "default"
        || m.starts_with("claude")
        || ["opus", "sonnet", "haiku", "fable"].iter().any(|n| m.starts_with(n));
    if claude {
        vec![]
    } else {
        vec!["-m".to_string(), m.to_string()]
    }
}

/// Codex's notice that it reads stdin as well (it does whenever stdin isn't
/// a terminal); the chat would otherwise show it as an error.
pub fn is_stderr_noise(line: &str) -> bool {
    line.trim() == "Reading additional input from stdin..."
}

/// How a Codex turn starts.
pub enum CodexStart<'a> {
    New,
    /// Codex's most recent session in this folder.
    Last,
    Resume(&'a str),
}

/// The arguments for one Codex turn. The prompt goes last, after `--`, so a
/// prompt that starts with `-` is not read as a flag.
pub fn exec_args(
    start: CodexStart<'_>,
    prompt: &str,
    model: &str,
    effort: Option<&str>,
    permission_mode: Option<&str>,
    project_path: &str,
) -> Vec<String> {
    let mut args = vec!["exec".to_string()];
    let resume = !matches!(start, CodexStart::New);
    match start {
        CodexStart::New => {}
        CodexStart::Last => args.extend(["resume".to_string(), "--last".to_string()]),
        CodexStart::Resume(id) => args.extend(["resume".to_string(), id.to_string()]),
    }
    args.extend(["--json".to_string(), "--skip-git-repo-check".to_string()]);
    if !resume {
        args.extend(["-C".to_string(), project_path.to_string()]);
    }
    args.extend(model_args(model));
    args.extend(effort_args(effort));
    args.extend(permission_args(permission_mode, resume));
    args.push("--".to_string());
    args.push(prompt.to_string());
    args
}

/// Turns Codex's events into Claude Code stream-json lines, one turn at a
/// time.
#[derive(Default)]
pub struct CodexTranslator {
    session_id: Option<String>,
    cwd: String,
    model: Option<String>,
    /// Tool calls already shown as started, so `item.completed` only adds
    /// the result.
    started: HashSet<String>,
    last_text: String,
    finished: bool,
}

impl CodexTranslator {
    /// `session_id` is the thread being resumed, if any: Codex announces
    /// `thread.started` for a resumed thread too, but the id is known first.
    pub fn new(cwd: &str, model: Option<String>, session_id: Option<String>) -> Self {
        Self { cwd: cwd.to_string(), model, session_id, ..Default::default() }
    }

    pub fn finished(&self) -> bool {
        self.finished
    }

    fn sid(&self) -> Value {
        self.session_id.clone().map(Value::String).unwrap_or(Value::Null)
    }

    fn assistant(&self, content: Value) -> String {
        json!({
            "type": "assistant",
            "message": { "role": "assistant", "content": [content] },
            "session_id": self.sid(),
        })
        .to_string()
    }

    fn tool_result(&self, tool_use_id: &str, content: String, is_error: bool) -> String {
        json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [{ "type": "tool_result", "tool_use_id": tool_use_id, "content": content, "is_error": is_error }],
            },
            "session_id": self.sid(),
        })
        .to_string()
    }

    fn tool_use(&self, id: &str, name: &str, input: Value) -> String {
        self.assistant(json!({ "type": "tool_use", "id": id, "name": name, "input": input }))
    }

    /// The tool call an item stands for: its name and input.
    fn tool_call(item: &Value) -> Option<(String, Value)> {
        match item["type"].as_str()? {
            "command_execution" => Some((
                "Bash".to_string(),
                json!({ "command": shell_command(item["command"].as_str().unwrap_or("")) }),
            )),
            "file_change" => Some(("apply_patch".to_string(), json!({ "changes": item["changes"] }))),
            "mcp_tool_call" => Some((
                format!("mcp__{}__{}", item["server"].as_str().unwrap_or("mcp"), item["tool"].as_str().unwrap_or("tool")),
                item["arguments"].clone(),
            )),
            "web_search" => Some(("WebSearch".to_string(), json!({ "query": item["query"] }))),
            "tool_call" => Some((item["tool"].as_str().unwrap_or("tool").to_string(), json!({}))),
            _ => None,
        }
    }

    /// A finished tool call's result text and whether it failed.
    fn tool_outcome(item: &Value) -> (String, bool) {
        match item["type"].as_str().unwrap_or("") {
            "command_execution" => {
                let output = item["aggregated_output"].as_str().unwrap_or("").to_string();
                let failed = item["status"] == "failed"
                    || item["status"] == "declined"
                    || item["exit_code"].as_i64().map_or(false, |c| c != 0);
                let text = match item["exit_code"].as_i64() {
                    Some(code) if code != 0 && output.trim().is_empty() => format!("Exit code {}", code),
                    _ => output,
                };
                (text, failed)
            }
            "file_change" => {
                let lines: Vec<String> = item["changes"]
                    .as_array()
                    .map(|changes| {
                        changes
                            .iter()
                            .map(|c| format!("{} {}", c["kind"].as_str().unwrap_or("update"), c["path"].as_str().unwrap_or("")))
                            .collect()
                    })
                    .unwrap_or_default();
                (lines.join("\n"), item["status"] == "failed")
            }
            "mcp_tool_call" => {
                if let Some(message) = item["error"]["message"].as_str() {
                    return (message.to_string(), true);
                }
                let text: Vec<String> = item["result"]["content"]
                    .as_array()
                    .map(|blocks| blocks.iter().filter_map(|b| b["text"].as_str().map(String::from)).collect())
                    .unwrap_or_default();
                (text.join("\n"), item["status"] == "failed")
            }
            "web_search" => (String::new(), false),
            _ => (String::new(), false),
        }
    }

    /// Translates one line of Codex output. Lines that aren't JSON (Codex
    /// prints nothing else on stdout with `--json`) are dropped.
    pub fn translate(&mut self, line: &str) -> Vec<String> {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return vec![] };
        let item = &event["item"];
        match event["type"].as_str().unwrap_or("") {
            "thread.started" => {
                if let Some(id) = event["thread_id"].as_str() {
                    self.session_id = Some(id.to_string());
                }
                vec![json!({
                    "type": "system",
                    "subtype": "init",
                    "session_id": self.sid(),
                    "cwd": self.cwd,
                    "model": self.model.clone().unwrap_or_else(|| "codex".to_string()),
                    "tools": [],
                    "agent": "codex",
                })
                .to_string()]
            }
            "item.started" => {
                let Some(id) = item["id"].as_str() else { return vec![] };
                match Self::tool_call(item) {
                    Some((name, input)) => {
                        self.started.insert(id.to_string());
                        vec![self.tool_use(id, &name, input)]
                    }
                    None => vec![],
                }
            }
            "item.completed" => self.item_completed(item),
            "turn.completed" => {
                self.finished = true;
                let usage = &event["usage"];
                vec![json!({
                    "type": "result",
                    "subtype": "success",
                    "is_error": false,
                    "result": self.last_text,
                    "session_id": self.sid(),
                    "num_turns": 1,
                    "usage": {
                        "input_tokens": usage["input_tokens"].as_i64().unwrap_or(0),
                        "output_tokens": usage["output_tokens"].as_i64().unwrap_or(0),
                        "cache_read_input_tokens": usage["cached_input_tokens"].as_i64().unwrap_or(0),
                        "cache_creation_input_tokens": usage["cache_write_input_tokens"].as_i64().unwrap_or(0),
                    },
                    "agent": "codex",
                })
                .to_string()]
            }
            "turn.failed" => {
                self.finished = true;
                let message = event["error"]["message"].as_str().unwrap_or("Codex stopped with an error").to_string();
                vec![json!({
                    "type": "result",
                    "subtype": "error_during_execution",
                    "is_error": true,
                    "result": message,
                    "session_id": self.sid(),
                    "agent": "codex",
                })
                .to_string()]
            }
            // A stream error Codex may retry; the turn's own end follows.
            "error" => match event["message"].as_str() {
                Some(message) => vec![self.assistant(json!({ "type": "text", "text": format!("Codex: {}", message) }))],
                None => vec![],
            },
            _ => vec![],
        }
    }

    fn item_completed(&mut self, item: &Value) -> Vec<String> {
        let id = item["id"].as_str().unwrap_or("").to_string();
        match item["type"].as_str().unwrap_or("") {
            "agent_message" => {
                let text = item["text"].as_str().unwrap_or("").to_string();
                if text.is_empty() {
                    return vec![];
                }
                self.last_text = text.clone();
                vec![self.assistant(json!({ "type": "text", "text": text }))]
            }
            "reasoning" => match item["text"].as_str().filter(|t| !t.is_empty()) {
                Some(text) => vec![self.assistant(json!({ "type": "thinking", "thinking": text }))],
                None => vec![],
            },
            "todo_list" => {
                let todos: Vec<Value> = item["items"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .map(|t| {
                                json!({
                                    "content": t["text"],
                                    "status": if t["completed"].as_bool().unwrap_or(false) { "completed" } else { "pending" },
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                vec![self.tool_use(&id, "TodoWrite", json!({ "todos": todos }))]
            }
            "error" => match item["message"].as_str() {
                Some(message) => vec![self.assistant(json!({ "type": "text", "text": format!("Codex: {}", message) }))],
                None => vec![],
            },
            _ => {
                let Some((name, input)) = Self::tool_call(item) else { return vec![] };
                let mut lines = Vec::new();
                if !self.started.remove(&id) {
                    lines.push(self.tool_use(&id, &name, input));
                }
                let (text, failed) = Self::tool_outcome(item);
                lines.push(self.tool_result(&id, text, failed));
                lines
            }
        }
    }
}

/// The command Codex ran, without the login shell it wraps every command in
/// (`/bin/bash -lc 'ls -la'` shows as `ls -la`, as Claude Code shows it).
pub(crate) fn shell_command(command: &str) -> String {
    const SHELLS: [&str; 6] = ["/bin/bash -lc ", "bash -lc ", "/bin/zsh -lc ", "zsh -lc ", "/bin/sh -c ", "sh -c "];
    let Some(rest) = SHELLS.iter().find_map(|shell| command.strip_prefix(shell)) else {
        return command.to_string();
    };
    let rest = rest.trim();
    if rest.len() >= 2 && rest.starts_with('\'') && rest.ends_with('\'') {
        return rest[1..rest.len() - 1].replace(r"'\''", "'");
    }
    if rest.len() >= 2 && rest.starts_with('"') && rest.ends_with('"') {
        return rest[1..rest.len() - 1].replace(r#"\""#, "\"");
    }
    rest.to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn codex_commands_show_without_their_shell() {
        assert_eq!(shell_command("/bin/bash -lc ls"), "ls");
        assert_eq!(shell_command("bash -lc 'ls -la src'"), "ls -la src");
        assert_eq!(shell_command(r#"/bin/zsh -lc "echo hi""#), "echo hi");
        assert_eq!(shell_command(r"bash -lc 'echo '\''quoted'\'''"), "echo 'quoted'");
        assert_eq!(shell_command("git status"), "git status");
    }

    use super::*;

    fn parse(lines: &[String]) -> Vec<Value> {
        lines.iter().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn run(events: &[&str]) -> (CodexTranslator, Vec<Value>) {
        let mut t = CodexTranslator::new("/work/app", None, None);
        let mut out = Vec::new();
        for e in events {
            out.extend(parse(&t.translate(e)));
        }
        (t, out)
    }

    #[test]
    fn a_whole_turn_reads_as_stream_json() {
        let (t, out) = run(&[
            r#"{"type":"thread.started","thread_id":"019b-thread"}"#,
            r#"{"type":"turn.started"}"#,
            r#"{"type":"item.completed","item":{"id":"item_0","type":"reasoning","text":"**Looking at the tests**"}}"#,
            r#"{"type":"item.started","item":{"id":"item_1","type":"command_execution","command":"bash -lc ls","aggregated_output":"","exit_code":null,"status":"in_progress"}}"#,
            r#"{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"bash -lc ls","aggregated_output":"README.md\nsrc\n","exit_code":0,"status":"completed"}}"#,
            r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"There are two entries."}}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":120,"cached_input_tokens":40,"output_tokens":12,"reasoning_output_tokens":4}}"#,
        ]);
        assert!(t.finished());
        assert_eq!(out.len(), 6);

        assert_eq!(out[0]["type"], "system");
        assert_eq!(out[0]["subtype"], "init");
        assert_eq!(out[0]["session_id"], "019b-thread");
        assert_eq!(out[0]["cwd"], "/work/app");

        assert_eq!(out[1]["message"]["content"][0]["type"], "thinking");

        let call = &out[2]["message"]["content"][0];
        assert_eq!(call["type"], "tool_use");
        assert_eq!(call["name"], "Bash");
        assert_eq!(call["input"]["command"], "ls");
        assert_eq!(call["id"], "item_1");

        let result = &out[3]["message"]["content"][0];
        assert_eq!(out[3]["type"], "user");
        assert_eq!(result["tool_use_id"], "item_1");
        assert_eq!(result["content"], "README.md\nsrc\n");
        assert_eq!(result["is_error"], false);

        assert_eq!(out[4]["message"]["content"][0]["text"], "There are two entries.");

        assert_eq!(out[5]["type"], "result");
        assert_eq!(out[5]["is_error"], false);
        assert_eq!(out[5]["result"], "There are two entries.");
        assert_eq!(out[5]["usage"]["input_tokens"], 120);
        assert_eq!(out[5]["usage"]["cache_read_input_tokens"], 40);
        assert_eq!(out[5]["session_id"], "019b-thread");
    }

    #[test]
    fn a_tool_seen_only_when_done_gets_its_call_and_result() {
        let (_, out) = run(&[
            r#"{"type":"item.completed","item":{"id":"item_3","type":"file_change","changes":[{"path":"src/a.rs","kind":"update"},{"path":"b.txt","kind":"add"}],"status":"completed"}}"#,
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["message"]["content"][0]["name"], "apply_patch");
        assert_eq!(out[1]["message"]["content"][0]["content"], "update src/a.rs\nadd b.txt");
    }

    #[test]
    fn failed_commands_and_mcp_errors_are_errors() {
        let (_, out) = run(&[
            r#"{"type":"item.completed","item":{"id":"c","type":"command_execution","command":"false","aggregated_output":"","exit_code":1,"status":"failed"}}"#,
            r#"{"type":"item.completed","item":{"id":"m","type":"mcp_tool_call","server":"docs","tool":"search","arguments":{"q":"x"},"result":null,"error":{"message":"server gone"},"status":"failed"}}"#,
        ]);
        assert_eq!(out[1]["message"]["content"][0]["is_error"], true);
        assert_eq!(out[1]["message"]["content"][0]["content"], "Exit code 1");
        assert_eq!(out[2]["message"]["content"][0]["name"], "mcp__docs__search");
        assert_eq!(out[2]["message"]["content"][0]["input"]["q"], "x");
        assert_eq!(out[3]["message"]["content"][0]["content"], "server gone");
        assert_eq!(out[3]["message"]["content"][0]["is_error"], true);
    }

    #[test]
    fn a_failed_turn_is_an_error_result() {
        let (t, out) = run(&[
            r#"{"type":"error","message":"Reconnecting... 1/5"}"#,
            r#"{"type":"turn.failed","error":{"message":"stream disconnected"}}"#,
        ]);
        assert!(t.finished());
        assert_eq!(out[0]["message"]["content"][0]["text"], "Codex: Reconnecting... 1/5");
        assert_eq!(out[1]["type"], "result");
        assert_eq!(out[1]["is_error"], true);
        assert_eq!(out[1]["result"], "stream disconnected");
    }

    #[test]
    fn todo_lists_show_as_todos() {
        let (_, out) = run(&[
            r#"{"type":"item.completed","item":{"id":"t","type":"todo_list","items":[{"text":"Write tests","completed":true},{"text":"Open PR","completed":false}]}}"#,
        ]);
        let todos = &out[0]["message"]["content"][0]["input"]["todos"];
        assert_eq!(out[0]["message"]["content"][0]["name"], "TodoWrite");
        assert_eq!(todos[0]["status"], "completed");
        assert_eq!(todos[1]["content"], "Open PR");
    }

    #[test]
    fn a_resumed_thread_keeps_its_id_and_noise_is_dropped() {
        let mut t = CodexTranslator::new("/p", Some("gpt-5.5".into()), Some("thread-1".into()));
        assert!(t.translate("not json").is_empty());
        assert!(t.translate(r#"{"type":"turn.started"}"#).is_empty());
        let out = parse(&t.translate(r#"{"type":"item.completed","item":{"id":"a","type":"agent_message","text":"hi"}}"#));
        assert_eq!(out[0]["session_id"], "thread-1");
        let init = parse(&t.translate(r#"{"type":"thread.started","thread_id":"thread-1"}"#));
        assert_eq!(init[0]["model"], "gpt-5.5");
    }

    #[test]
    fn exec_args_for_new_and_resumed_chats() {
        let new = exec_args(CodexStart::New, "-fix it", "opus", Some("max"), Some("plan"), "/p");
        assert_eq!(
            new,
            ["exec", "--json", "--skip-git-repo-check", "-C", "/p", "-c", "model_reasoning_effort=\"xhigh\"", "--sandbox", "read-only", "--", "-fix it"]
        );
        let resumed = exec_args(CodexStart::Resume("abc"), "go on", "gpt-5.5", None, None, "/p");
        assert_eq!(
            resumed,
            ["exec", "resume", "abc", "--json", "--skip-git-repo-check", "-m", "gpt-5.5", "--dangerously-bypass-approvals-and-sandbox", "--", "go on"]
        );
        let last = exec_args(CodexStart::Last, "x", "default", None, Some("acceptEdits"), "/p");
        assert_eq!(&last[..3], ["exec", "resume", "--last"]);
        assert!(last.windows(2).any(|w| w == ["-c", "sandbox_mode=\"workspace-write\""]));
    }

    #[test]
    fn the_stdin_notice_is_not_an_error() {
        assert!(is_stderr_noise("Reading additional input from stdin..."));
        assert!(!is_stderr_noise("Error: Not logged in. Run `codex login` or set CODEX_API_KEY."));
    }

    #[test]
    fn claude_models_are_not_passed_to_codex() {
        for m in ["default", "", "opus", "sonnet[1m]", "claude-opus-4-1", "haiku"] {
            assert!(model_args(m).is_empty(), "{}", m);
        }
        assert_eq!(model_args("gpt-5.5-codex"), ["-m", "gpt-5.5-codex"]);
    }

    /// Runs the installed `codex` for real: a new thread, then a resumed turn
    /// that runs a command, read through the translator. Needs a model Codex
    /// can reach (a signed-in Codex, or a provider set in `$CODEX_HOME`), so
    /// it only runs with `OPCLAUDE_CODEX_E2E=1` and `--ignored`.
    #[test]
    #[ignore]
    fn real_codex_turns() {
        if std::env::var("OPCLAUDE_CODEX_E2E").as_deref() != Ok("1") {
            return;
        }
        let project = std::env::temp_dir().join(format!("opclaude-codex-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("a.txt"), "hi").unwrap();
        let dir = project.to_string_lossy().into_owned();

        let turn = |start: CodexStart<'_>, prompt: &str, sid: Option<String>| -> Vec<Value> {
            let args = exec_args(start, prompt, "default", Some("low"), None, &dir);
            let out = std::process::Command::new("codex")
                .args(&args)
                .current_dir(&project)
                .stdin(std::process::Stdio::null())
                .output()
                .expect("codex runs");
            assert!(out.status.success(), "codex failed: {}", String::from_utf8_lossy(&out.stderr));
            let mut t = CodexTranslator::new(&dir, None, sid);
            let lines: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().flat_map(|l| t.translate(l)).collect();
            assert!(t.finished());
            parse(&lines)
        };

        let first = turn(CodexStart::New, "say hello", None);
        assert_eq!(first[0]["subtype"], "init");
        let thread = first[0]["session_id"].as_str().unwrap().to_string();
        let result = first.last().unwrap();
        assert_eq!(result["type"], "result");
        assert_eq!(result["is_error"], false);
        assert!(!result["result"].as_str().unwrap().is_empty());
        let home = super::super::coding_agents::codex_home().unwrap();
        assert!(super::super::coding_agents::is_codex_session(&home, &thread));

        let second = turn(CodexStart::Resume(&thread), "list the files", Some(thread.clone()));
        assert_eq!(second[0]["session_id"], thread.as_str());
        let bash = second
            .iter()
            .find(|m| m["message"]["content"][0]["name"] == "Bash")
            .expect("a Bash tool call");
        let id = bash["message"]["content"][0]["id"].clone();
        let output = second
            .iter()
            .find(|m| m["message"]["content"][0]["tool_use_id"] == id)
            .expect("its result");
        assert!(output["message"]["content"][0]["content"].as_str().unwrap().contains("a.txt"));
        assert_eq!(second.last().unwrap()["type"], "result");
        let _ = std::fs::remove_dir_all(&project);
    }
}
