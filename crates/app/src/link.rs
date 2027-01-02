//! The way to the background service and to the command line program.

use brainlink_proto::Res;
use brainlink_proto::ipc::{Client, LocalReq, LocalRes, Status};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Asks the service, and starts it if it does not run. Errors of the server
/// come back as errors too.
pub fn call(client: &mut Option<Client>, req: &LocalReq) -> Result<LocalRes, String> {
    for _ in 0..2 {
        if client.is_none() {
            *client = Some(connect()?);
        }
        match client.as_mut().map(|c| c.call(req)) {
            Some(Ok(LocalRes::Error { message } | LocalRes::Remote { res: Res::Error { message, .. } })) => {
                return Err(message);
            }
            Some(Ok(res)) => return Ok(res),
            // The service was restarted. Connect again and repeat once.
            _ => *client = None,
        }
    }
    Err("The background service does not answer.".into())
}

pub fn status(client: &mut Option<Client>) -> Result<Status, String> {
    match call(client, &LocalReq::Status)? {
        LocalRes::Status(status) => Ok(status),
        _ => Err("The background service does not answer.".into()),
    }
}

fn connect() -> Result<Client, String> {
    // `start` also replaces a service that an update has left behind.
    if let Ok(mut client) = Client::connect()
        && !client.outdated().unwrap_or(false)
    {
        return Ok(client);
    }
    let started = command().arg("start").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    started.map_err(|e| format!("The background service could not be started: {e}"))?;
    Client::connect().map_err(|e| format!("The background service is not running: {e}"))
}

pub fn start_service() {
    let _ = connect();
}

/// Runs the command line program and returns what it prints.
pub fn run(args: &[&str]) -> Result<String, String> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    match command().args(args).stdin(Stdio::null()).output() {
        Ok(o) if o.status.success() => Ok(text(&o.stdout)),
        Ok(o) => Err(text(&o.stderr)),
        Err(e) => Err(e.to_string()),
    }
}

/// The command line program lies next to this one, or in the search path.
fn command() -> Command {
    let name = format!("brainlink{}", std::env::consts::EXE_SUFFIX);
    let near = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join(&name))).filter(|p| p.is_file());
    let cmd = Command::new(near.unwrap_or_else(|| PathBuf::from(name)));
    #[cfg(windows)]
    let cmd = {
        let mut cmd = cmd;
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // no console window
        cmd
    };
    cmd
}

/// After an update on Linux, where on Windows the installer does this, and for
/// another title bar. `place` is the page to open.
pub fn restart(place: &str) {
    // The program file was replaced, so the path may end in " (deleted)".
    if let Ok(exe) = std::env::current_exe() {
        let path = exe.to_string_lossy();
        let _ = Command::new(path.trim_end_matches(" (deleted)")).arg(place).spawn();
    }
}

/// Opens a folder in the file manager, or the folder of a file.
pub fn show(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let text = path.to_string_lossy().replace('/', "\\");
        // Explorer has its own idea of quoting. A path cannot contain quotes.
        let arg = if path.is_dir() { format!("\"{text}\"") } else { format!("/select,\"{text}\"") };
        let _ = Command::new("explorer").raw_arg(arg).spawn();
    }
    #[cfg(not(windows))]
    {
        let folder = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        let _ = Command::new("xdg-open").arg(folder).spawn();
    }
}

/// Opens a web page in the browser of the user, and nothing but web pages.
pub fn browse(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let mut cmd = if cfg!(windows) { Command::new("rundll32") } else { Command::new("xdg-open") };
    if cfg!(windows) {
        cmd.arg("url.dll,FileProtocolHandler");
    }
    let _ = cmd.arg(url).spawn();
}
