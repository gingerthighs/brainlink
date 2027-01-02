mod git;
mod hooks;
mod listen;
mod local;
mod mcp;
mod names;
mod net;
mod secrets;
mod service;
mod setup;
mod store;
mod sync;
mod sys;
mod tools;
mod update;

use anyhow::{Context, Result, bail};
use brainlink_proto::ipc::{self, LocalReq, LocalRes};
use brainlink_proto::{Access, Req, Res};
use std::time::{Duration, Instant};

const USAGE: &str = "\
BrainLink: shared notes, chat and tasks for coding agents

  brainlink join CODE [DEVICE]     connect this PC to a server
  brainlink setup [AGENT]          connect Claude Code, Codex and OpenCode
                                   (--remove undoes it)
  brainlink link PROJECT [--new]   connect the current folder to a project
  brainlink status                 connection, projects, agents, problems
  brainlink invite USER [PROJECT]  invite a person (or your own next PC)
  brainlink devices                list devices, 'devices revoke ID' locks one out
  brainlink send TO TEXT           write to '#project', 'user' or 'user/agent'
  brainlink start | stop           control the background service
  brainlink update                 install the newest release

Used by programs:
  brainlink service                run the service in the foreground
  brainlink mcp [KIND]             MCP server for an agent (stdio)
  brainlink hook AGENT EVENT       agent hook";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let ["hook", agent, event] = args[..] {
        std::process::exit(hooks::run(agent, event));
    }
    if let Err(e) = run(&args) {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run(args: &[&str]) -> Result<()> {
    match args {
        ["service"] => service()?,
        ["mcp"] => mcp::run(None)?,
        ["mcp", kind] => mcp::run(Some(kind.to_string()))?,
        ["start"] => drop(local::renew()?),
        ["update", rest @ ..] => update::run(rest)?,
        ["stop"] => {
            if let Ok(mut client) = ipc::Client::connect() {
                client.call(&LocalReq::Shutdown)?;
                // Closing the connections takes a moment. Whoever replaces the
                // program next needs it to be gone.
                let _ = service_lock(Duration::from_secs(5), || false);
            }
        }
        ["join", code] => join(code, &device_name())?,
        ["join", code, device] => join(code, device)?,
        ["link", project, rest @ ..] => {
            let cwd = std::env::current_dir()?.to_string_lossy().into_owned();
            let create = rest.contains(&"--new");
            let LocalRes::Text { text } = local::call(&LocalReq::Link { cwd, project: project.to_string(), create })?
            else {
                bail!("unexpected answer")
            };
            println!("This folder belongs to project '{text}' now.");
        }
        // For the app: which agents are here, and which are connected.
        ["setup", "--list"] => setup::list(),
        ["setup", rest @ ..] => {
            let wanted: Vec<&str> = rest.iter().filter(|a| !a.starts_with("--")).copied().collect();
            setup::run(&wanted, rest.contains(&"--remove"))?;
        }
        ["status"] => status()?,
        ["invite", user, projects @ ..] => {
            let projects = projects.iter().map(|p| (p.to_string(), Access::Write)).collect();
            let req = Req::InviteCreate { user: user.to_string(), owner: false, projects, ttl_hours: 48 };
            let Res::Invite { code, .. } = local::remote(req)? else { bail!("unexpected answer") };
            println!("Valid once, for 48 hours. Send it over a private channel:\n\n  brainlink join {code}\n");
        }
        ["devices"] => {
            let Res::Devices { devices } = local::remote(Req::DeviceList)? else { bail!("unexpected answer") };
            for d in devices {
                println!("{}  {}  {}{}", d.id, d.user, d.name, if d.online { "  (online)" } else { "" });
            }
        }
        ["devices", "revoke", id] => drop(local::remote(Req::DeviceRevoke { id: id.to_string() })?),
        ["send", to, text @ ..] if !text.is_empty() => {
            let LocalRes::Status(s) = local::call(&LocalReq::Status)? else { bail!("unexpected answer") };
            let (from, to, body) = (s.user, to.to_string(), text.join(" "));
            local::remote(Req::MsgSend { id: String::new(), from, to, body, git: Default::default() })?;
        }
        _ => println!("{USAGE}"),
    }
    Ok(())
}

fn join(code: &str, device: &str) -> Result<()> {
    let LocalRes::Text { text } = local::call(&LocalReq::Join { code: code.into(), device: device.into() })? else {
        bail!("unexpected answer")
    };
    println!("Connected. You are '{text}' on device '{device}'.");
    Ok(())
}

fn device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().to_lowercase())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "pc".into())
}

fn status() -> Result<()> {
    let LocalRes::Status(s) = local::call(&LocalReq::Status)? else { bail!("unexpected answer") };
    if !s.joined {
        println!("Not connected to a server yet. Run: brainlink join CODE");
        println!("version: {}", s.version);
        return Ok(());
    }
    let link = match (s.connected, s.rtt_ms) {
        (true, Some(ms)) => format!("online ({}, {ms} ms)", s.path),
        (true, None) => "online".into(),
        _ => "offline".into(),
    };
    println!("{} on {}: {link}", s.user, s.device);
    println!("version: {}", s.version);
    println!("vault: {}", s.vault.display());
    for p in &s.projects {
        let members: Vec<&str> = p.members.iter().map(|m| m.0.as_str()).collect();
        println!("project {} ({})", p.id, members.join(", "));
    }
    for a in &s.sessions {
        let name = if a.name.is_empty() { String::new() } else { format!("  ({})", a.name) };
        let asleep = if a.deaf { ", cannot be woken before its next prompt" } else { "" };
        println!("agent {} in {}{asleep}{name}", a.address(), a.project);
    }
    for w in &s.warnings {
        println!("! {w}");
    }
    Ok(())
}

/// Ctrl+C, or the end of the session under systemd.
async fn ended() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// The service holds this lock as long as it lives. Waits for it, unless
/// `give_up` says that there is no point.
fn service_lock(patience: Duration, give_up: impl Fn() -> bool) -> Result<Option<std::fs::File>> {
    let lock = std::fs::File::create(ipc::home().join("service.lock"))?;
    let start = Instant::now();
    while lock.try_lock().is_err() {
        if start.elapsed() > patience || give_up() {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(Some(lock))
}

/// Whether a running service is going to stay. One of an older version, as an
/// update may leave it behind, is asked to make room.
fn stays() -> bool {
    let Ok(mut running) = ipc::Client::connect() else { return false };
    match running.outdated() {
        Ok(true) => {
            let _ = running.call(&LocalReq::Shutdown);
            false
        }
        Ok(false) => true,
        // It is just closing its connections.
        Err(_) => false,
    }
}

fn service() -> Result<()> {
    let home = ipc::home();
    std::fs::create_dir_all(&home)?;
    let Some(_lock) = service_lock(Duration::from_secs(8), stays)? else {
        // Not an error, or systemd would try again every few seconds.
        eprintln!("the service is already running");
        return Ok(());
    };
    // One thread is plenty for a handful of agents.
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
        let service = service::Service::new(home).await?;
        let version = Some(env!("CARGO_PKG_VERSION").to_string());
        if service.store().get("setup")? != version {
            let problem = setup::refresh().err().map(|e| format!("agents could not be set up again: {e:#}"));
            service.warn("#setup", problem);
            service.store().set("setup", env!("CARGO_PKG_VERSION"))?;
        }
        let connection = tokio::spawn(service.clone().run_connection());
        tokio::spawn(service.clone().run_codex());
        tokio::spawn(service.clone().run_rounds());
        let watcher = tokio::spawn(service.clone().run_watcher());
        let result = tokio::select! {
            r = listen::listen(service.clone()) => r.context("local link"),
            r = watcher => r?.context("vault watcher"),
            _ = connection => Ok(()),
            _ = service.stop.notified() => Ok(()),
            _ = ended() => Ok(()),
        };
        service.net.close().await;
        result
    })
}
