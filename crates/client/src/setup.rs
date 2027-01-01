//! `brainlink setup`: connects the agents on this PC.
//!
//! Other settings in the same files stay as they are, and the first change
//! leaves a copy next to the file (`*.before-brainlink`).

use anyhow::{Context, Result, bail};
use brainlink_proto::ipc;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const AGENTS: [&str; 3] = ["claude", "codex", "opencode"];
const BEGIN: &str = "# >>> brainlink (managed by `brainlink setup`)";
const END: &str = "# <<< brainlink";

pub fn run(wanted: &[&str], remove: bool) -> Result<()> {
    for name in wanted {
        if !AGENTS.contains(name) {
            bail!("unknown agent '{name}', choose from: {}", AGENTS.join(", "));
        }
    }
    let exe = std::env::current_exe()?;
    let mut found = false;
    for agent in AGENTS {
        let dir = config_dir(agent);
        if !(wanted.contains(&agent) || wanted.is_empty() && dir.is_dir()) {
            continue;
        }
        found = true;
        match agent {
            "claude" => claude(&dir, &exe, remove)?,
            "codex" => codex(&dir, &exe, remove)?,
            _ => opencode(&dir, &exe, remove)?,
        }
        println!("{agent}: {}", if remove { "removed" } else { "connected, restart running sessions" });
        if agent == "codex" && !remove {
            println!("       Codex asks you to trust new hooks: run /hooks in Codex once.");
        }
    }
    if !found {
        println!("No supported agent found. Any other MCP client can use this command:\n  {} mcp", exe.display());
    }
    Ok(())
}

pub fn list() {
    for agent in AGENTS {
        println!("{agent} {}", state(agent, &config_dir(agent)));
    }
}

fn state(agent: &str, dir: &Path) -> &'static str {
    let (file, sign) = match agent {
        "claude" => ("settings.json", " hook claude "),
        "codex" => ("config.toml", BEGIN),
        _ => ("plugins/brainlink.js", "brainlink"),
    };
    let connected = std::fs::read_to_string(dir.join(file)).is_ok_and(|text| text.contains(sign));
    if connected {
        "connected"
    } else if dir.is_dir() {
        "found"
    } else {
        "missing"
    }
}

fn config_dir(agent: &str) -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = ipc::user_home();
    match agent {
        "claude" => var("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
        "codex" => var("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
        _ => var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")).join("opencode"),
    }
}

/// A shell command that works in sh, PowerShell and cmd alike.
fn command(exe: &Path, args: &str) -> String {
    let exe = exe.to_string_lossy();
    if exe.contains(' ') { format!("\"{exe}\" {args}") } else { format!("{exe} {args}") }
}

/// Claude Code runs hooks in Git Bash on Windows, which needs forward slashes.
fn slashes(exe: &Path) -> PathBuf {
    if cfg!(windows) { exe.to_string_lossy().replace('\\', "/").into() } else { exe.into() }
}

fn claude(dir: &Path, exe: &Path, remove: bool) -> Result<()> {
    let exe = slashes(exe);
    let hook = |event: &str, timeout: u32| json!({"type": "command", "command": command(&exe, &format!("hook claude {event}")), "timeout": timeout});
    let mut wait = hook("wait", 12 * 3600 + 60);
    wait["asyncRewake"] = json!(true);
    let hooks = json!({
        // No waiting hook here: without a terminal, Claude Code does not start
        // before all hooks of this event have ended, even asynchronous ones.
        "SessionStart": [{"hooks": [hook("start", 20)]}],
        "UserPromptSubmit": [{"hooks": [hook("prompt", 10)]}],
        "PreToolUse": [{"matcher": "Edit|Write|MultiEdit|NotebookEdit", "hooks": [hook("edit", 5)]}],
        "Stop": [{"hooks": [wait]}],
        "SessionEnd": [{"hooks": [hook("end", 5)]}],
    });
    edit_json(&dir.join("settings.json"), |root| merge_hooks(root, &hooks, remove))?;
    // User-wide MCP servers live next to the folder, or inside a custom one.
    let main = if std::env::var_os("CLAUDE_CONFIG_DIR").is_some_and(|d| !d.is_empty()) {
        dir.join(".claude.json")
    } else {
        ipc::user_home().join(".claude.json")
    };
    edit_json(&main, |root| {
        let servers = object(root, "mcpServers")?;
        servers.remove("brainlink");
        if !remove {
            servers.insert("brainlink".into(), json!({"type": "stdio", "command": exe, "args": ["mcp", "claude"]}));
        }
        Ok(())
    })
}

fn codex(dir: &Path, exe: &Path, remove: bool) -> Result<()> {
    let hook = |event: &str, timeout: u32| json!({"type": "command", "command": command(exe, &format!("hook codex {event}")), "timeout": timeout});
    let hooks = json!({
        "SessionStart": [{"hooks": [hook("start", 20)]}],
        "UserPromptSubmit": [{"hooks": [hook("prompt", 10)]}],
        "PreToolUse": [{"matcher": "apply_patch|Edit|Write", "hooks": [hook("edit", 5)]}],
        "Stop": [{"hooks": [hook("stop", 10)]}],
    });
    edit_json(&dir.join("hooks.json"), |root| merge_hooks(root, &hooks, remove))?;
    let file = dir.join("config.toml");
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let mut text = without_block(&old);
    if !remove {
        if text.contains("[mcp_servers.brainlink]") {
            bail!("{} already has its own brainlink entry, remove it first", file.display());
        }
        // A JSON string is also a valid TOML string.
        let exe = serde_json::to_string(&exe.to_string_lossy())?;
        text = format!(
            "{}\n\n{BEGIN}\n[mcp_servers.brainlink]\ncommand = {exe}\nargs = [\"mcp\", \"codex\"]\n{END}\n",
            text.trim_end()
        );
    }
    replace(&file, &old, &text)
}

fn without_block(text: &str) -> String {
    match (text.find(BEGIN), text.find(END)) {
        (Some(from), Some(to)) if from < to => {
            let rest = text[to + END.len()..].trim_start_matches(['\r', '\n']);
            let gap = if rest.is_empty() { "\n" } else { "\n\n" };
            format!("{}{gap}{rest}", text[..from].trim_end())
        }
        _ => text.to_string(),
    }
}

fn opencode(dir: &Path, exe: &Path, remove: bool) -> Result<()> {
    let file = dir.join("plugins").join("brainlink.js");
    if remove {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(dir.join("plugins"))?;
    let text = include_str!("opencode.js")
        .replace("__EXE__", &serde_json::to_string(&exe.to_string_lossy())?)
        .replace("__ADDRESS__", &serde_json::to_string(&ipc::address())?);
    std::fs::write(file, text)?;
    Ok(())
}

fn object<'a>(root: &'a mut Map<String, Value>, key: &str) -> Result<&'a mut Map<String, Value>> {
    root.entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .with_context(|| format!("'{key}' has an unknown format"))
}

/// Replaces our own hooks and keeps everybody else's.
fn merge_hooks(root: &mut Map<String, Value>, ours: &Value, remove: bool) -> Result<()> {
    let hooks = object(root, "hooks")?;
    for groups in hooks.values_mut().filter_map(Value::as_array_mut) {
        for group in groups.iter_mut() {
            if let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                list.retain(|h| !is_ours(h["command"].as_str().unwrap_or("")));
            }
        }
        groups.retain(|g| g["hooks"].as_array().is_none_or(|l| !l.is_empty()));
    }
    if !remove {
        for (event, groups) in ours.as_object().expect("built above") {
            let list = hooks.entry(event).or_insert_with(|| json!([]));
            let list = list.as_array_mut().with_context(|| format!("hooks for '{event}' have an unknown format"))?;
            list.extend(groups.as_array().expect("built above").iter().cloned());
        }
    }
    hooks.retain(|_, groups| groups.as_array().is_none_or(|l| !l.is_empty()));
    if hooks.is_empty() {
        root.remove("hooks");
    }
    Ok(())
}

fn is_ours(command: &str) -> bool {
    let command = command.replace(['"', '\\'], "/");
    let program = command.split(" hook ").next().unwrap_or("").trim_end_matches(['/', ' ']);
    command.contains(" hook ") && matches!(program.rsplit('/').next(), Some("brainlink" | "brainlink.exe"))
}

fn edit_json(file: &Path, change: impl FnOnce(&mut Map<String, Value>) -> Result<()>) -> Result<()> {
    let old = std::fs::read_to_string(file).unwrap_or_default();
    let mut root: Map<String, Value> = if old.trim().is_empty() {
        Map::new()
    } else {
        serde_json::from_str(&old)
            .with_context(|| format!("{} is not valid JSON, nothing was changed", file.display()))?
    };
    change(&mut root).with_context(|| file.display().to_string())?;
    if root.is_empty() && !backup(file).exists() {
        // Nothing left, and no copy of an older version: the file was ours.
        return if old.contains("brainlink") { Ok(std::fs::remove_file(file)?) } else { Ok(()) };
    }
    replace(file, &old, &(serde_json::to_string_pretty(&root)? + "\n"))
}

fn backup(file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    file.with_file_name(format!("{name}.before-brainlink"))
}

fn replace(file: &Path, old: &str, new: &str) -> Result<()> {
    if old == new {
        return Ok(());
    }
    let name = file.file_name().context("no file name")?.to_string_lossy().into_owned();
    let backup = backup(file);
    if file.exists() && !backup.exists() {
        std::fs::copy(file, &backup)?;
    }
    // Follow a link, as dotfile managers use them, instead of replacing it.
    let target = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    let tmp = target.with_file_name(format!("{name}.brainlink-tmp"));
    std::fs::write(&tmp, new)?;
    if let Ok(meta) = std::fs::metadata(&target) {
        std::fs::set_permissions(&tmp, meta.permissions())?;
    }
    std::fs::rename(&tmp, &target).with_context(|| format!("could not write {}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_are_added_once_and_removed_cleanly() {
        let start =
            json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "notify.sh"}]}]}});
        let mut root = start.as_object().unwrap().clone();
        let cmd = command(Path::new("C:/My Apps/brainlink.exe"), "hook claude wait");
        let ours = json!({"Stop": [{"hooks": [{"command": cmd}]}], "SessionStart": [{"hooks": [{"command": cmd}]}]});
        merge_hooks(&mut root, &ours, false).unwrap();
        merge_hooks(&mut root, &ours, false).unwrap();
        assert_eq!(root["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(root["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        merge_hooks(&mut root, &ours, true).unwrap();
        assert_eq!(Value::Object(root), start);
        assert!(!is_ours("other-brainlink hook x") && !is_ours("brainlink status"));
    }

    #[test]
    fn files_of_others_keep_their_values_and_ours_disappear() {
        let dir = tempfile::tempdir().unwrap();
        let (theirs, ours) = (dir.path().join("a.json"), dir.path().join("b.json"));
        let text = "{\n  \"z\": 0.11278300000412855,\n  \"a\": 2.9699999999999998\n}\n";
        std::fs::write(&theirs, text).unwrap();
        let hooks = json!({"Stop": [{"hooks": [{"command": "/usr/bin/brainlink hook codex stop"}]}]});
        for file in [&theirs, &ours] {
            edit_json(file, |root| merge_hooks(root, &hooks, false)).unwrap();
            assert!(std::fs::read_to_string(file).unwrap().contains("brainlink hook"));
            edit_json(file, |root| merge_hooks(root, &hooks, true)).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), text);
        assert_eq!(std::fs::read_to_string(backup(&theirs)).unwrap(), text);
        assert!(!ours.exists());
    }

    #[test]
    fn the_app_learns_which_agents_are_connected() {
        let dir = tempfile::tempdir().unwrap();
        let exe = Path::new("/usr/bin/brainlink");
        assert_eq!(state("codex", &dir.path().join("nothing")), "missing");
        for agent in ["codex", "opencode"] {
            let run = if agent == "codex" { codex } else { opencode };
            let dir = dir.path().join(agent);
            std::fs::create_dir_all(&dir).unwrap();
            assert_eq!(state(agent, &dir), "found");
            run(&dir, exe, false).unwrap();
            assert_eq!(state(agent, &dir), "connected");
            run(&dir, exe, true).unwrap();
            assert_eq!(state(agent, &dir), "found");
        }
        // Its other file lies outside of the folder, so only this one here.
        let file = dir.path().join("settings.json");
        let hooks = json!({"Stop": [{"hooks": [{"command": command(exe, "hook claude wait")}]}]});
        edit_json(&file, |root| merge_hooks(root, &hooks, false)).unwrap();
        assert_eq!(state("claude", dir.path()), "connected");
    }

    #[test]
    fn toml_block_can_be_removed() {
        let text = format!("a = 1\n\n{BEGIN}\n[mcp_servers.brainlink]\n{END}\n\n[b]\nc = 2\n");
        assert_eq!(without_block(&text), "a = 1\n\n[b]\nc = 2\n");
        assert_eq!(without_block("a = 1\n"), "a = 1\n");
    }
}
