//! `brainlink hook AGENT EVENT`: called by the agents themselves.
//!
//! A hook must never get in the way of the agent. If anything goes wrong it
//! stays silent and exits with 0.

use crate::{local, setup, sys};
use brainlink_proto::ipc::{Caller, Client, LocalReq, LocalRes};
use serde_json::{Value, json};
use std::io::Read;
use std::time::Duration;

/// Exit code 2 of a Claude Code hook with `asyncRewake` wakes the session.
const WAKE: i32 = 2;
/// A session may stay open over a long weekend.
pub const WAIT_SECONDS: u64 = 7 * 24 * 3600;
const RETRY: Duration = Duration::from_secs(3);

pub fn run(agent: &str, event: &str) -> i32 {
    let mut input = String::new();
    if std::io::stdin().take(4 * 1024 * 1024).read_to_string(&mut input).is_err() {
        return 0;
    }
    let input: Value = serde_json::from_str(&input).unwrap_or_default();
    let Some(session) = input["session_id"].as_str() else { return 0 };
    let caller = Caller {
        kind: agent.to_string(),
        session: Some(session.to_string()),
        cwd: input["cwd"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()),
        ancestors: sys::ancestors(),
        program: None,
        config: Some(setup::config_dir(agent)),
        name: None,
    };
    let ours = input["prompt"].as_str().is_some_and(is_automatic);
    let req = match event {
        "start" => LocalReq::SessionStart { caller },
        "prompt" if ours => LocalReq::Woken { caller },
        "prompt" => LocalReq::Poll { caller, human: true },
        "stop" => LocalReq::Poll { caller, human: false },
        "wait" | "listen" | "open" if !stays_open() => return 0,
        // The same session goes on, and its hook still waits.
        "open" if input["source"] == "compact" => return 0,
        // Without a terminal, Claude Code may hold back a new session until
        // all hooks of its start have ended, even asynchronous ones.
        "open" if std::env::var("CLAUDE_CODE_ENTRYPOINT").is_ok_and(|e| e != "cli") => return 0,
        "wait" | "listen" | "open" => LocalReq::Wait { caller, seconds: WAIT_SECONDS, busy: event == "listen" },
        "edit" => LocalReq::BeforeEdit { caller, files: edited_files(&input["tool_input"]) },
        "end" => LocalReq::SessionEnd { caller },
        _ => return 0,
    };
    if event == "start" {
        // A good moment to notice an update that nobody restarted the service for.
        let _ = local::renew();
    }
    let res = if matches!(req, LocalReq::Wait { .. }) { wait(&req) } else { local::call(&req).ok() };
    let Some(LocalRes::Text { text }) = res else { return 0 };
    if text.is_empty() {
        return 0;
    }
    let context = |name: &str| json!({"hookSpecificOutput": {"hookEventName": name, "additionalContext": text}});
    let output = match event {
        "start" => context("SessionStart"),
        "prompt" => context("UserPromptSubmit"),
        "edit" => context("PreToolUse"),
        // "block" means: do not stop yet, here is something to look at.
        "stop" => json!({"decision": "block", "reason": text}),
        "wait" | "listen" | "open" => {
            eprintln!("{text}");
            return WAKE;
        }
        _ => return 0,
    };
    println!("{output}");
    0
}

/// Waits for news, also while the service is replaced by an update. Giving up
/// there would leave every idle session deaf until its user types something.
fn wait(req: &LocalReq) -> Option<LocalRes> {
    let parents = sys::ancestors();
    if let Ok(res) = local::connect().ok()?.call(req) {
        return Some(res);
    }
    loop {
        std::thread::sleep(RETRY);
        // Does the agent still live?
        if sys::ancestors() != parents {
            return None;
        }
        // Does not start the service: somebody may have stopped it on purpose.
        if let Ok(mut client) = Client::connect()
            && let Ok(res) = client.call(req)
        {
            return Some(res);
        }
    }
}

/// A single `claude -p "..."` ends after its answer, but only once all hooks are
/// done. Waiting there would block the script that called it. Set
/// `BRAINLINK_WAIT=1` for a program that keeps such a session open on purpose.
fn stays_open() -> bool {
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    is("BRAINLINK_WAIT", "1") || !is("CLAUDE_CODE_SESSION_ATTENDED", "0")
}

/// Waking an agent looks like a prompt to its hooks: Codex passes on our text,
/// Claude Code wraps it in a notification. Neither may count as the user, or
/// the limit for messages without a user would start anew each time.
fn is_automatic(prompt: &str) -> bool {
    let prompt = prompt.trim_start();
    prompt.starts_with("[BrainLink]") || prompt.starts_with("<task-notification>")
}

/// Claude names the file. Codex sends a patch that lists its files.
fn edited_files(input: &Value) -> Vec<String> {
    for key in ["file_path", "notebook_path", "path", "filePath"] {
        if let Some(file) = input[key].as_str() {
            return vec![file.to_string()];
        }
    }
    let patch = ["input", "patch", "command"].iter().find_map(|k| input[*k].as_str()).or(input.as_str()).unwrap_or("");
    let marks = ["*** Update File: ", "*** Add File: ", "*** Delete File: ", "*** Move to: "];
    patch.lines().filter_map(|l| marks.iter().find_map(|m| l.strip_prefix(m))).map(|f| f.trim().to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_users_from_wake_ups() {
        assert!(is_automatic("[BrainLink] 1 message(s)."));
        assert!(is_automatic("<task-notification>\n<summary>Stop hook feedback</summary>\n[BrainLink] 1"));
        assert!(!is_automatic("What does [BrainLink] mean?"));
    }

    #[test]
    fn finds_edited_files() {
        assert_eq!(edited_files(&json!({"file_path": "/a/b.rs"})), ["/a/b.rs"]);
        let patch = "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-x\n+y\n*** Add File: b.rs\n+z\n*** End Patch";
        assert_eq!(edited_files(&json!({"command": patch})), ["src/a.rs", "b.rs"]);
        assert!(edited_files(&json!({"command": "ls"})).is_empty());
    }
}
