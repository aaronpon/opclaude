//! Account usage from claude-swap (`cswap`), for the usage panel.
//!
//! `cswap list --json` gives every account's 5-hour and 7-day usage and reset
//! times. `cswap auto --once --dry-run --json` gives the auto-switch
//! threshold and what auto-switch would do right now; `--dry-run` never
//! switches and never writes cswap's state. Both outputs are cswap's stable
//! `--json` contract (docs/json-output.md in claude-swap).

use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::process::Command;

/// How many times the active account has changed while opcode runs. A chat
/// process keeps the sign-in it started with, so a live chat started before
/// a switch is let go and the next prompt resumes it in a new process.
static ACCOUNT_SWITCHES: AtomicU64 = AtomicU64::new(0);

/// Notes that the active Claude account changed.
pub(crate) fn note_account_switch() {
    ACCOUNT_SWITCHES.fetch_add(1, Ordering::SeqCst);
}

/// The number of account switches so far (see `note_account_switch`).
pub(crate) fn account_switches() -> u64 {
    ACCOUNT_SWITCHES.load(Ordering::SeqCst)
}

/// Whether `cswap switch ... --json` output reports a change of account:
/// anything but an error or `"switched": false`.
pub(crate) fn output_switched(out: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(out.trim()) {
        Ok(v) => v.get("error").is_none() && v.get("switched") != Some(&serde_json::Value::Bool(false)),
        Err(_) => false,
    }
}

pub(crate) async fn run_cswap(args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("cswap");
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let output = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| "cswap did not answer within 30 seconds".to_string())?
        .map_err(|e| format!("cswap is not installed or not on PATH: {}", e))?;
    // `cswap auto --once` reports its outcome in the exit code, so a non-zero
    // exit still carries a valid answer on stdout.
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if stdout.trim().is_empty() {
        return Err(format!("cswap {} printed nothing", args.join(" ")));
    }
    if args.first() == Some(&"switch") && output_switched(&stdout) {
        note_account_switch();
    }
    Ok(stdout)
}

/// Returns `{ "list": <cswap list --json>, "auto": [<cswap auto events>] }`.
/// `auto` is empty when the dry run fails; the account list still shows.
#[tauri::command]
pub async fn get_cswap_status() -> Result<serde_json::Value, String> {
    let list_out = run_cswap(&["list", "--json"]).await?;
    let auto_out = run_cswap(&["auto", "--once", "--dry-run", "--json"]).await.ok();
    status_from(&list_out, auto_out.as_deref())
}

/// Builds the status from what the two commands printed. `cswap list --json`
/// is one object (pretty-printed over many lines); `cswap auto --json` is one
/// object per line, and lines that are not JSON are skipped.
pub(crate) fn status_from(list_out: &str, auto_out: Option<&str>) -> Result<serde_json::Value, String> {
    let list: serde_json::Value = serde_json::from_str(list_out)
        .map_err(|e| format!("cswap list --json was not valid JSON: {}", e))?;
    if let Some(message) = list.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()) {
        return Err(format!("cswap list: {}", message));
    }
    let auto: Vec<serde_json::Value> = auto_out
        .unwrap_or("")
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event.is_object())
        .collect();
    Ok(serde_json::json!({ "list": list, "auto": auto }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_output_says_whether_the_account_changed() {
        assert!(output_switched(r#"{"switched": true, "message": "Switched to account 2"}"#));
        assert!(output_switched(r#"{"message": "Switched to account 2"}"#));
        assert!(!output_switched(r#"{"switched": false, "message": "Already the best account"}"#));
        assert!(!output_switched(r#"{"error": {"message": "no such account"}}"#));
        assert!(!output_switched("not json"));
    }

    /// `cswap list --json` as cswap 1.3.0b1 prints it, with made-up accounts.
    const LIST: &str = r#"{
  "schemaVersion": 1,
  "activeAccountNumber": 2,
  "accounts": [
    {
      "number": 2,
      "email": "alpha@example.com",
      "active": true,
      "usageStatus": "ok",
      "usage": {
        "fiveHour": { "pct": 2.0, "resetsAt": "2026-12-07T15:39:59+00:00", "countdown": "4h 49m", "clock": "23:39" },
        "sevenDay": { "pct": 23.0, "resetsAt": "2026-12-11T22:59:59+00:00", "expectedPct": 35.6, "aheadOfPace": false }
      },
      "plan": { "label": "Pro", "tier": "default_claude_ai" }
    }
  ],
  "unclaimedCredentials": []
}"#;

    /// `cswap auto --once --dry-run --json` as cswap 1.3.0b1 prints it.
    const AUTO: &str = concat!(
        r#"{"schemaVersion": 1, "event": "poll", "ts": "2026-12-07T10:50:00Z", "active": {"number": 2, "email": "alpha@example.com"}, "headroomPct": {"2": 77.0}, "threshold": 97.0, "weeklyThreshold": 50.0}"#,
        "
",
        r#"{"schemaVersion": 1, "event": "no-switch", "ts": "2026-12-07T10:50:00Z", "reason": "below-threshold", "detail": ""}"#,
        "
",
    );

    #[test]
    fn a_pretty_printed_list_and_its_events_are_read() {
        let status = status_from(LIST, Some(AUTO)).unwrap();
        assert_eq!(status["list"]["activeAccountNumber"], 2);
        assert_eq!(status["list"]["accounts"][0]["usage"]["fiveHour"]["pct"], 2.0);
        let auto = status["auto"].as_array().unwrap();
        assert_eq!(auto.len(), 2);
        assert_eq!(auto[0]["event"], "poll");
        assert_eq!(auto[0]["weeklyThreshold"], 50.0);
        assert_eq!(auto[1]["reason"], "below-threshold");
    }

    #[test]
    fn a_failed_dry_run_still_gives_the_accounts() {
        let status = status_from(LIST, None).unwrap();
        assert_eq!(status["auto"], serde_json::json!([]));
        assert_eq!(status["list"]["accounts"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn stray_lines_in_the_event_stream_are_skipped() {
        let out = format!("Checking usage...
{}
[1, 2]

", AUTO.lines().next().unwrap());
        let status = status_from(LIST, Some(&out)).unwrap();
        let auto = status["auto"].as_array().unwrap();
        assert_eq!(auto.len(), 1);
        assert_eq!(auto[0]["event"], "poll");
    }

    #[test]
    fn an_unreadable_list_is_an_error() {
        let err = status_from("No accounts yet", Some(AUTO)).unwrap_err();
        assert!(err.starts_with("cswap list --json was not valid JSON"), "{}", err);
    }

    #[test]
    fn a_cswap_error_payload_is_reported_as_its_message() {
        let out = r#"{"schemaVersion":1,"error":{"type":"ConfigError","message":"settings.json is not valid JSON"}}"#;
        assert_eq!(status_from(out, None).unwrap_err(), "cswap list: settings.json is not valid JSON");
    }
}
