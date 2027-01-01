//! What a session is called in its own program. People know their sessions by
//! that name, so BrainLink uses it too.

use brainlink_proto::rules;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// What the program of an agent says about one of its sessions.
#[derive(Debug, Default, PartialEq)]
pub struct Known {
    pub name: Option<String>,
    /// Whether it is waiting for its user, and since when.
    pub idle: Option<(bool, i64)>,
}

/// Claude Code describes every running session in `sessions/<process id>.json`.
fn claude_session(config: &Path, pid: u32) -> Option<Value> {
    let text = std::fs::read_to_string(config.join("sessions").join(format!("{pid}.json"))).ok()?;
    serde_json::from_str(&text).ok()
}

/// An MCP server is not told which session it works for. Without this, a tool
/// call before the first hook would look like one more agent.
pub fn session_of(kind: &str, pids: &[u32], config: &Path) -> Option<String> {
    let pid = *pids.first().filter(|_| kind == "claude")?;
    Some(claude_session(config, pid)?["sessionId"].as_str()?.to_string())
}

pub fn look_up(kind: &str, session: &str, pids: &[u32], config: &Path) -> Known {
    let mut known = Known::default();
    let name = match kind {
        "claude" => {
            let mut running = pids.iter().filter_map(|pid| claude_session(config, *pid));
            let Some(own) = running.find(|s| s["sessionId"] == session) else { return known };
            known.idle = own["status"].as_str().map(|s| (s == "idle", own["statusUpdatedAt"].as_i64().unwrap_or(0)));
            // "derived" is a stopgap made from the folder, until there is a real one.
            own["name"].as_str().filter(|_| own["nameSource"] != "derived").map(str::to_string)
        }
        "codex" => codex_name(session, config),
        _ => None,
    };
    known.name = name.map(|n| rules::title(&n)).filter(|n| !n.is_empty());
    known
}

fn codex_name(session: &str, config: &Path) -> Option<String> {
    let text = tail(&config.join("session_index.jsonl"), 512 * 1024)?;
    let mut lines = text.lines().rev().filter(|l| l.contains(session)).filter_map(|l| serde_json::from_str(l).ok());
    Some(lines.find(|l: &Value| l["id"] == session)?["thread_name"].as_str()?.to_string())
}

/// The end of a file that only grows.
fn tail(file: &Path, max: u64) -> Option<String> {
    let mut file = std::fs::File::open(file).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_are_called_what_their_program_calls_them() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let file = dir.path().join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let name = |kind: &str, session: &str| look_up(kind, session, &[7, 42], dir.path()).name;
        let own = || session_of("claude", &[7, 42], dir.path());
        assert_eq!(name("claude", "a"), None);
        file("sessions/42.json", r#"{"sessionId": "a", "name": "app-3f", "nameSource": "derived"}"#);
        assert_eq!(name("claude", "a"), None);
        let text = r#"{"sessionId": "a", "name": "Login\n umbauen", "nameSource": "auto", "status": "idle", "statusUpdatedAt": 5}"#;
        file("sessions/42.json", text);
        assert_eq!(name("claude", "a").as_deref(), Some("Login umbauen"));
        assert_eq!(look_up("claude", "a", &[42], dir.path()).idle, Some((true, 5)));
        assert_eq!(name("claude", "b"), None);
        // The MCP bridge is a child of the agent itself.
        assert_eq!(own(), None);
        file("sessions/7.json", r#"{"sessionId": "b"}"#);
        assert_eq!(own().as_deref(), Some("b"));

        let index = "{\"id\":\"x\",\"thread_name\":\"Alt\"}\n{\"id\":\"y\",\"thread_name\":\"Y\"}\n{\"id\":\"x\",\"thread_name\":\"Neu\"}\n{\"id\":\"xy\",\"thread_name\":\"x\"}\n";
        file("session_index.jsonl", index);
        assert_eq!(name("codex", "x").as_deref(), Some("Neu"));
        assert_eq!(name("codex", "z"), None);
    }
}
