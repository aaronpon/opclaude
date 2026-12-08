//! Runs a command the user picked from a chat reply (a shell code block, or a
//! `! command` that Claude Code asks the user to type) in the chat's project
//! folder, without opening a console window, and streams its output back to
//! that chat. The user starts every run with a click; nothing here runs a
//! command on its own.
//!
//! Each run reports on the event `user-command:<run id>` with payloads
//! `{kind: "out" | "err", text}` and finally `{kind: "exit", code}` (`code` is
//! null when the process was killed or its status is unknown). Input typed in
//! the chat goes to the command's stdin a line at a time; a program that needs
//! a real terminal (full-screen, password prompts that read the console
//! directly) is better opened with `user_command_open_terminal`.

use serde::Serialize;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};

#[derive(Default)]
pub struct UserCommandState {
    runs: Mutex<HashMap<String, RunHandle>>,
}

struct RunHandle {
    pid: Option<u32>,
    stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
}

#[derive(Clone, Serialize)]
struct Chunk<'a> {
    kind: &'a str,
    text: String,
}

#[derive(Clone, Serialize)]
struct Exit {
    kind: &'static str,
    code: Option<i32>,
}

/// Which shell runs a command, from the code block's language ("bash",
/// "powershell", "cmd", …). On Windows: `cmd`/`bat` blocks go to cmd.exe,
/// `bash`/`sh` blocks to Git Bash when `git_bash` is found, everything else to
/// Windows PowerShell with UTF-8 output. Elsewhere: PowerShell blocks go to
/// `pwsh`, the rest to the login shell (`$SHELL -lc`, so a GUI app sees the
/// same PATH as a terminal).
pub fn shell_invocation(
    hint: &str,
    command: &str,
    windows: bool,
    git_bash: Option<&str>,
    login_shell: Option<&str>,
) -> (String, Vec<String>) {
    let hint = hint.to_ascii_lowercase();
    if windows {
        match hint.as_str() {
            "cmd" | "bat" | "batch" => {
                return ("cmd.exe".into(), vec!["/D".into(), "/S".into(), "/C".into(), command.into()]);
            }
            "bash" | "sh" | "shell" | "zsh" => {
                if let Some(bash) = git_bash {
                    return (bash.into(), vec!["-lc".into(), command.into()]);
                }
            }
            _ => {}
        }
        let script = format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8; {}",
            command
        );
        return (
            "powershell.exe".into(),
            vec!["-NoLogo".into(), "-NoProfile".into(), "-ExecutionPolicy".into(), "Bypass".into(), "-Command".into(), script],
        );
    }
    if matches!(hint.as_str(), "powershell" | "ps1" | "pwsh" | "ps") {
        return ("pwsh".into(), vec!["-NoLogo".into(), "-NoProfile".into(), "-Command".into(), command.into()]);
    }
    let shell = login_shell.filter(|s| !s.is_empty()).unwrap_or("/bin/sh");
    (shell.into(), vec!["-lc".into(), command.into()])
}

/// Splits `buf` into the text that is complete UTF-8 (invalid bytes become
/// U+FFFD) and the bytes of a character cut off at the end, which are kept
/// for the next read so output is not garbled at chunk boundaries.
pub fn take_utf8(buf: &[u8]) -> (String, Vec<u8>) {
    let mut out = String::new();
    let mut rest = buf;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                out.push_str(s);
                return (out, Vec::new());
            }
            Err(e) => {
                let (good, bad) = rest.split_at(e.valid_up_to());
                out.push_str(std::str::from_utf8(good).unwrap_or_default());
                match e.error_len() {
                    // A character cut off at the end: keep its bytes
                    None => return (out, bad.to_vec()),
                    Some(n) => {
                        out.push('\u{FFFD}');
                        rest = &bad[n..];
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
fn git_bash() -> Option<String> {
    let mut candidates = vec![
        r"C:\Program Files\Git\bin\bash.exe".to_string(),
        r"C:\Program Files (x86)\Git\bin\bash.exe".to_string(),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(format!(r"{}\Programs\Git\bin\bash.exe", local));
    }
    candidates.into_iter().find(|p| std::path::Path::new(p).exists())
}

#[cfg(not(windows))]
fn git_bash() -> Option<String> {
    None
}

fn pipe_output<R: AsyncRead + Unpin + Send + 'static>(app: AppHandle, event: String, kind: &'static str, mut reader: R) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        let mut carry: Vec<u8> = Vec::new();
        loop {
            match reader.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    carry.extend_from_slice(&buf[..n]);
                    let (text, rest) = take_utf8(&carry);
                    carry = rest;
                    if !text.is_empty() {
                        let _ = app.emit(&event, Chunk { kind, text });
                    }
                }
            }
        }
        if !carry.is_empty() {
            let _ = app.emit(&event, Chunk { kind, text: String::from_utf8_lossy(&carry).into_owned() });
        }
    })
}

/// Starts `command` in `cwd`. `shell` is the code block's language.
#[tauri::command]
pub async fn user_command_start(
    app: AppHandle,
    state: State<'_, Arc<UserCommandState>>,
    run_id: String,
    command: String,
    cwd: String,
    shell: String,
) -> Result<(), String> {
    if run_id.is_empty() || !run_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("invalid run id".into());
    }
    if command.trim().is_empty() {
        return Err("Nothing to run".into());
    }
    if !std::path::Path::new(&cwd).is_dir() {
        return Err(format!("The chat's folder was not found: {}", cwd));
    }
    let login_shell = std::env::var("SHELL").ok();
    let (program, args) = shell_invocation(&shell, &command, cfg!(windows), git_bash().as_deref(), login_shell.as_deref());

    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(unix)]
    cmd.process_group(0); // so Stop ends what the command started too

    let mut child = cmd.spawn().map_err(|e| format!("Could not start {}: {}", program, e))?;
    let event = format!("user-command:{}", run_id);
    let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take()));
    state.runs.lock().unwrap().insert(run_id.clone(), RunHandle { pid: child.id(), stdin: stdin.clone() });

    let out = child.stdout.take().map(|r| pipe_output(app.clone(), event.clone(), "out", r));
    let err = child.stderr.take().map(|r| pipe_output(app.clone(), event.clone(), "err", r));
    let state = state.inner().clone();
    tokio::spawn(async move {
        let status = child.wait().await;
        for task in [out, err].into_iter().flatten() {
            let _ = task.await;
        }
        state.runs.lock().unwrap().remove(&run_id);
        let code = status.ok().and_then(|s| s.code());
        let _ = app.emit(&event, Exit { kind: "exit", code });
    });
    Ok(())
}

/// Sends a line of input to a running command.
#[tauri::command]
pub async fn user_command_input(state: State<'_, Arc<UserCommandState>>, run_id: String, text: String) -> Result<(), String> {
    let stdin = state
        .runs
        .lock()
        .unwrap()
        .get(&run_id)
        .map(|r| r.stdin.clone())
        .ok_or("The command is no longer running")?;
    let mut guard = stdin.lock().await;
    let pipe = guard.as_mut().ok_or("The command's input is closed")?;
    let line = if text.ends_with('\n') { text } else { format!("{}\n", text) };
    pipe.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
    pipe.flush().await.map_err(|e| e.to_string())
}

/// Stops a running command and everything it started.
#[tauri::command]
pub async fn user_command_stop(state: State<'_, Arc<UserCommandState>>, run_id: String) -> Result<(), String> {
    let pid = state.runs.lock().unwrap().get(&run_id).and_then(|r| r.pid);
    let Some(pid) = pid else { return Ok(()) };
    #[cfg(windows)]
    {
        let mut kill = std::process::Command::new("taskkill");
        kill.args(["/T", "/F", "/PID", &pid.to_string()]);
        crate::claude_binary::hide_console(&mut kill);
        kill.output().map_err(|e| e.to_string())?;
    }
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-TERM", &format!("-{}", pid)])
            .output()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Opens the command in a terminal window of its own, in `cwd`, for programs
/// that need a real terminal. The window stays open when it finishes.
#[tauri::command]
pub async fn user_command_open_terminal(command: String, cwd: String, shell: String) -> Result<(), String> {
    if !std::path::Path::new(&cwd).is_dir() {
        return Err(format!("The chat's folder was not found: {}", cwd));
    }
    #[cfg(windows)]
    {
        let hint = shell.to_ascii_lowercase();
        let mut cmd = std::process::Command::new("cmd.exe");
        cmd.current_dir(&cwd);
        if matches!(hint.as_str(), "cmd" | "bat" | "batch") {
            cmd.args(["/C", "start", "", "cmd.exe", "/K", &command]);
        } else {
            cmd.args(["/C", "start", "", "powershell.exe", "-NoExit", "-NoLogo", "-Command", &command]);
        }
        crate::claude_binary::hide_console(&mut cmd);
        cmd.spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = shell;
        let line = format!("cd {} && {}", sh_quote(&cwd), command);
        let script = format!("tell application \"Terminal\" to do script \"{}\"", line.replace('\\', "\\\\").replace('"', "\\\""));
        std::process::Command::new("osascript").args(["-e", &script, "-e", "tell application \"Terminal\" to activate"]).spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = shell;
        let line = format!("{}; exec \"${{SHELL:-/bin/sh}}\"", command);
        std::process::Command::new("x-terminal-emulator")
            .current_dir(&cwd)
            .args(["-e", "sh", "-c", &line])
            .spawn()
            .map_err(|e| format!("Could not open a terminal (x-terminal-emulator): {}", e))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_runs_powershell_by_default_with_utf8_output() {
        let (program, args) = shell_invocation("powershell", "Get-Date", true, None, None);
        assert_eq!(program, "powershell.exe");
        assert!(args.last().unwrap().ends_with("; Get-Date"));
        assert!(args.last().unwrap().contains("OutputEncoding"));
        let (program, _) = shell_invocation("console", "dir", true, None, None);
        assert_eq!(program, "powershell.exe");
    }

    #[test]
    fn windows_cmd_and_bash_blocks() {
        let (program, args) = shell_invocation("cmd", "dir /b", true, None, None);
        assert_eq!((program.as_str(), args.last().unwrap().as_str()), ("cmd.exe", "dir /b"));
        let bash = r"C:\Program Files\Git\bin\bash.exe";
        let (program, args) = shell_invocation("bash", "ls -la", true, Some(bash), None);
        assert_eq!(program, bash);
        assert_eq!(args, vec!["-lc", "ls -la"]);
        // No Git Bash: PowerShell runs it
        assert_eq!(shell_invocation("sh", "ls", true, None, None).0, "powershell.exe");
    }

    #[test]
    fn elsewhere_the_login_shell_runs_it() {
        assert_eq!(shell_invocation("bash", "ls", false, None, Some("/bin/zsh")), ("/bin/zsh".to_string(), vec!["-lc".to_string(), "ls".to_string()]));
        assert_eq!(shell_invocation("bash", "ls", false, None, None).0, "/bin/sh");
        assert_eq!(shell_invocation("powershell", "Get-Date", false, None, None).0, "pwsh");
    }

    #[test]
    fn utf8_cut_at_a_chunk_boundary_is_carried() {
        let text = "héllo ✓".as_bytes();
        let cut = text.len() - 1; // inside the 3-byte check mark
        let (first, carry) = take_utf8(&text[..cut]);
        assert_eq!(first, "héllo ");
        let mut rest = carry;
        rest.extend_from_slice(&text[cut..]);
        assert_eq!(take_utf8(&rest), ("✓".to_string(), vec![]));
    }

    #[test]
    fn invalid_bytes_become_replacement_characters() {
        assert_eq!(take_utf8(b"a\xffb"), ("a\u{FFFD}b".to_string(), vec![]));
    }
}
