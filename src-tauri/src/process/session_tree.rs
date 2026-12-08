//! Ending a Claude Code process without ending the jobs it started.
//!
//! The Bash and PowerShell tools run each command in a shell that Claude Code
//! starts as its own child. A command run in the background (a build, Metro,
//! an emulator) lives on under that shell after the tool call returns. Read
//! from a running Claude Code 2.1.337 on Windows: `claude.exe` sits in a job
//! object, but those shells (`bash.exe -c "source …/shell-snapshots/…"`) and
//! what they start are outside it, so ending `claude.exe` alone leaves them
//! running. Measured the same way: TerminateProcess on `claude.exe` left a
//! background `sleep` running; `taskkill /T` ended it with the rest of the tree.
//!
//! `end_session_tree` ends the Claude Code process and everything under it
//! (MCP servers such as the Telegram plugin's, Remote Control sessions) except
//! the subtree of each shell whose parent is a `claude.exe`. Those belong to the
//! user and are left to finish or to be stopped by the user.

/// One running process, as the tree walk needs it.
#[derive(Clone, Debug)]
pub struct ProcEntry {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    /// Creation time as a FILETIME value; 0 when it could not be read.
    pub created: u64,
}

/// Shells the Bash and PowerShell tools run commands in.
const TOOL_SHELLS: [&str; 4] = ["bash.exe", "sh.exe", "powershell.exe", "pwsh.exe"];

fn is_claude(name: &str) -> bool {
    name.eq_ignore_ascii_case("claude.exe")
}

fn is_tool_shell(name: &str) -> bool {
    TOOL_SHELLS.iter().any(|s| name.eq_ignore_ascii_case(s))
}

/// The processes to end for the tree rooted at `root`, root first. A process
/// counts as a child only if it started after its parent, so a process whose
/// parent exited and whose parent id was reused is not taken for a child.
pub fn pids_to_end(root: u32, procs: &[ProcEntry]) -> Vec<u32> {
    let Some(root_entry) = procs.iter().find(|p| p.pid == root) else {
        return Vec::new();
    };
    let mut out = vec![root];
    let mut stack = vec![root_entry];
    while let Some(parent) = stack.pop() {
        for child in procs.iter().filter(|p| p.parent == parent.pid && p.pid != parent.pid) {
            if child.created != 0 && parent.created != 0 && child.created < parent.created {
                continue;
            }
            if is_claude(&parent.name) && is_tool_shell(&child.name) {
                continue;
            }
            if out.contains(&child.pid) {
                continue;
            }
            out.push(child.pid);
            stack.push(child);
        }
    }
    out
}

/// Ends the Claude Code process `pid` and its descendants, sparing the
/// shells its tools started (see the module docs). Returns how many processes
/// were ended.
#[cfg(windows)]
pub fn end_session_tree(pid: u32) -> usize {
    let procs = snapshot();
    let mut ended = 0;
    for target in pids_to_end(pid, &procs) {
        if terminate(target) {
            ended += 1;
        }
    }
    if ended == 0 {
        // The snapshot failed or missed the root: still end the root itself.
        if terminate(pid) {
            ended = 1;
        }
    }
    log::info!("Ended {} process(es) of Claude Code tree {}", ended, pid);
    ended
}

#[cfg(windows)]
fn terminate(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if handle.is_null() {
            return false;
        }
        let ok = TerminateProcess(handle, 1) != 0;
        CloseHandle(handle);
        ok
    }
}

#[cfg(windows)]
fn creation_time(pid: u32) -> u64 {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return 0;
        }
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        CloseHandle(handle);
        if ok {
            ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64
        } else {
            0
        }
    }
}

#[cfg(windows)]
fn snapshot() -> Vec<ProcEntry> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut entry) != 0;
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            out.push(ProcEntry {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..len]),
                created: 0,
            });
            more = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    for p in out.iter_mut() {
        p.created = creation_time(p.pid);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, parent: u32, name: &str, created: u64) -> ProcEntry {
        ProcEntry { pid, parent, name: name.to_string(), created }
    }

    /// The shape of a chat process seen under opcode with Claude Code 2.1.337.
    fn chat_tree() -> Vec<ProcEntry> {
        vec![
            p(1, 0, "opcode.exe", 10),
            p(100, 1, "claude.exe", 20),
            p(101, 100, "conhost.exe", 21),
            p(110, 100, "bash.exe", 30),
            p(111, 110, "bash.exe", 31),
            p(112, 111, "bash.exe", 32),
            p(113, 112, "cargo.exe", 33),
            p(120, 100, "bash.exe", 40),
            p(121, 120, "node.exe", 41),
            p(130, 100, "bun.exe", 25),
            p(131, 130, "node.exe", 26),
        ]
    }

    #[test]
    fn spares_tool_shells_and_their_jobs() {
        let mut pids = pids_to_end(100, &chat_tree());
        pids.sort();
        assert_eq!(pids, vec![100, 101, 130, 131]);
    }

    #[test]
    fn ends_remote_control_sessions_but_not_their_shells() {
        let procs = vec![
            p(200, 1, "claude.exe", 10),
            p(201, 200, "conhost.exe", 11),
            p(210, 200, "claude.exe", 12),
            p(211, 210, "conhost.exe", 13),
            p(220, 210, "bash.exe", 14),
            p(221, 220, "emulator.exe", 15),
        ];
        let mut pids = pids_to_end(200, &procs);
        pids.sort();
        assert_eq!(pids, vec![200, 201, 210, 211]);
    }

    #[test]
    fn a_shell_started_by_something_else_is_ended() {
        // An MCP server launched through a shell is not a tool shell.
        let procs = vec![
            p(300, 1, "claude.exe", 10),
            p(310, 300, "cmd.exe", 11),
            p(311, 310, "bash.exe", 12),
        ];
        let mut pids = pids_to_end(300, &procs);
        pids.sort();
        assert_eq!(pids, vec![300, 310, 311]);
    }

    #[test]
    fn a_reused_parent_id_is_not_a_child() {
        // 400 started after 401's original parent (also pid 400) exited.
        let procs = vec![p(400, 1, "claude.exe", 50), p(401, 400, "node.exe", 40)];
        assert_eq!(pids_to_end(400, &procs), vec![400]);
    }

    #[test]
    fn a_missing_root_ends_nothing() {
        assert!(pids_to_end(999, &chat_tree()).is_empty());
    }

    /// Run by hand against a live Claude Code process:
    /// `OPCODE_TREE_PID=<claude pid> cargo test end_live_tree -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn end_live_tree() {
        let pid: u32 = std::env::var("OPCODE_TREE_PID").unwrap().parse().unwrap();
        assert!(end_session_tree(pid) > 0);
    }
}
