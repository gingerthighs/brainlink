//! `brainlink mcp`: a thin bridge between an agent (MCP over stdio) and the
//! service. Agents start one per session, so it has no async runtime, no
//! database and no network code running.

use crate::{local, names, setup, sys, tools};
use anyhow::Result;
use brainlink_proto::ipc::{Caller, Client, LocalReq, LocalRes};
use brainlink_proto::rules;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub fn run(kind: Option<String>) -> Result<()> {
    let cwd = std::env::current_dir()?.to_string_lossy().into_owned();
    let ancestors = sys::ancestors();
    let program = ancestors.first().and_then(|pid| sys::program(*pid));
    let caller = Arc::new(Mutex::new(Caller { cwd, ancestors, program, ..Default::default() }));
    // Codex has no waiting hook, so a Codex thread is reopened after a service
    // restart through the session id from its MCP metadata. Remember which
    // sessions already have an attachment that reconnects on its own.
    let attached = Arc::new(Mutex::new(HashSet::new()));
    let mut stdin = std::io::stdin().lock();
    let mut line = String::new();
    loop {
        line.clear();
        if stdin.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue };
        let Some(method) = msg.get("method").and_then(Value::as_str) else { continue };
        let params = msg.get("params").cloned().unwrap_or_default();
        match method {
            "initialize" => {
                let client = params["clientInfo"]["name"].as_str().unwrap_or("agent");
                let first = {
                    let mut caller = caller.lock().unwrap();
                    let first = caller.kind.is_empty();
                    caller.kind = kind.clone().unwrap_or_else(|| kind_of(client));
                    caller.config = Some(setup::config_dir(&caller.kind));
                    first
                };
                if first {
                    let caller = caller.clone();
                    std::thread::spawn(move || stay_attached(&caller));
                }
                let asked = params["protocolVersion"].as_str().unwrap_or("");
                let version = VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]);
                reply(
                    &id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "brainlink", "version": env!("CARGO_PKG_VERSION")},
                        "instructions": "Shared memory, chat and tasks for all agents and people on this project, also on other PCs. Whenever your user wants something from another agent or person, or mentions BrainLink, shared notes or tasks: use these tools right away. Start with brain_status if you have not seen a [BrainLink] briefing. Search notes before exploring; record decisions and a handoff. Leave no task open without a word.",
                    }),
                )?;
            }
            "ping" => reply(&id, json!({}))?,
            "tools/list" => reply(&id, json!({"tools": tools::definitions()}))?,
            "tools/call" => {
                let mut caller = caller.lock().unwrap().clone();
                if codex_session(&mut caller, &params["_meta"]) {
                    attach_codex(&attached, &caller);
                }
                if caller.session.is_none() {
                    caller.session = own_session(&caller);
                }
                // A waiting msg_inbox must not block the other tools.
                std::thread::spawn(move || {
                    let name = params["name"].as_str().unwrap_or("").to_string();
                    let args = params.get("arguments").cloned().unwrap_or(json!({}));
                    let (text, failed) = match local::call(&LocalReq::Tool { caller, name, args }) {
                        Ok(LocalRes::Text { text }) => (text, false),
                        Ok(_) => ("unexpected answer from the service".into(), true),
                        Err(e) => (format!("{e:#}"), true),
                    };
                    let _ = reply(&id, json!({"content": [{"type": "text", "text": text}], "isError": failed}));
                });
            }
            _ => send(&json!({
                "jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}
            }))?,
        }
    }
}

fn own_session(caller: &Caller) -> Option<String> {
    names::session_of(&caller.kind, &caller.ancestors, caller.config.as_deref()?)
}

/// Codex says with every call which session it is for. One Codex process may
/// serve several sessions in different folders.
fn codex_session(caller: &mut Caller, meta: &Value) -> bool {
    let turn = &meta["x-codex-turn-metadata"];
    let Some(id) = turn["session_id"].as_str().or(meta["threadId"].as_str()) else { return false };
    caller.session = Some(id.to_string());
    if let Some(mut folders) = turn["workspaces"].as_object().map(|w| w.keys()).filter(|k| k.len() == 1) {
        caller.cwd = folders.next().cloned().unwrap_or_default();
    }
    true
}

fn attach_codex(attached: &Mutex<HashSet<String>>, caller: &Caller) {
    let Some(session) = &caller.session else { return };
    let key = format!("{session}\0{}", caller.cwd);
    if !attached.lock().unwrap().insert(key) {
        return;
    }
    let caller = caller.clone();
    std::thread::spawn(move || {
        loop {
            attach(caller.clone());
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    });
}

fn attach(caller: Caller) {
    if let Ok(mut client) = Client::connect()
        && client.send(&LocalReq::Attach { caller }).is_ok()
    {
        while client.recv().is_ok() {}
    }
}

/// `claude-code` → `claude`, `codex-mcp-client` → `codex`, others by name.
fn kind_of(client: &str) -> String {
    let client = client.to_lowercase();
    for kind in ["claude", "codex", "opencode", "gemini", "cursor", "copilot"] {
        if client.contains(kind) {
            return kind.into();
        }
    }
    let mut slug = rules::slug(&client).unwrap_or_else(|| "agent".into());
    slug.truncate(20);
    slug.trim_end_matches('-').to_string()
}

/// Holds a connection for as long as the agent lives. The service sees it
/// close and marks the agent as gone, even after a crash.
fn stay_attached(caller: &Mutex<Caller>) {
    loop {
        let mut caller = caller.lock().unwrap().clone();
        caller.session = own_session(&caller);
        attach(caller);
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
}

fn reply(id: &Value, result: Value) -> Result<()> {
    send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn send(msg: &Value) -> Result<()> {
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, msg)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}
