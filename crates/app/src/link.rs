//! Talks to the background service without ever blocking the window.

use brainlink_proto::ipc::{Client, LocalReq, LocalRes};
use brainlink_proto::{Req, Res};
use eframe::egui::Context;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// What an answer is for.
#[derive(Debug, Clone, PartialEq)]
pub enum For {
    Status,
    Chats,
    History(String),
    Agents,
    Tasks(String),
    Hits(String),
    Versions(String),
    Version(String),
    Devices,
    Invite,
    Sent,
    /// Reload tasks, projects and so on afterwards.
    Change,
    Join,
    Setup,
    /// The new version and its page, or nothing.
    UpdateCheck,
    Update,
    /// Something changed on the server or in the connection.
    Live,
}

pub struct Link {
    jobs: Sender<(For, LocalReq)>,
    answers: Receiver<(For, LocalRes)>,
    results: Sender<(For, LocalRes)>,
    ctx: Context,
}

impl Link {
    pub fn new(ctx: &Context) -> Self {
        let (jobs, todo) = channel::<(For, LocalReq)>();
        let (results, answers) = channel();
        let (out, window) = (results.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut client = None;
            for (what, req) in todo {
                let res = call(&mut client, &req).unwrap_or_else(|message| LocalRes::Error { message });
                if out.send((what, res)).is_err() {
                    return;
                }
                window.request_repaint();
            }
        });
        let (out, window) = (results.clone(), ctx.clone());
        std::thread::spawn(move || {
            loop {
                if let Ok(mut client) = Client::connect()
                    && client.send(&LocalReq::Watch).is_ok() {
                        while let Ok(res) = client.recv() {
                            if out.send((For::Live, res)).is_err() {
                                return;
                            }
                            window.request_repaint();
                        }
                    }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        Self { jobs, answers, results, ctx: ctx.clone() }
    }

    pub fn close(&self) {
        self.ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
    }

    pub fn ask(&self, what: For, req: LocalReq) {
        let _ = self.jobs.send((what, req));
    }

    pub fn remote(&self, what: For, req: Req) {
        self.ask(what, LocalReq::Remote { req });
    }

    pub fn next(&self) -> Option<(For, LocalRes)> {
        // Unpack server answers, so the views handle one kind of error only.
        Some(match self.answers.try_recv().ok()? {
            (what, LocalRes::Remote { res: Res::Error { message, .. } }) => (what, LocalRes::Error { message }),
            other => other,
        })
    }

    /// Runs the command line program and reports its output.
    pub fn run(&self, what: For, args: &'static [&'static str]) {
        let (out, window) = (self.results.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
            let res = match command().args(args).stdin(Stdio::null()).output() {
                Ok(o) if o.status.success() => LocalRes::Text { text: text(&o.stdout) },
                Ok(o) => LocalRes::Error { message: text(&o.stderr) },
                Err(e) => LocalRes::Error { message: e.to_string() },
            };
            let _ = out.send((what, res));
            window.request_repaint();
        });
    }
}

fn call(client: &mut Option<Client>, req: &LocalReq) -> Result<LocalRes, String> {
    for _ in 0..2 {
        if client.is_none() {
            *client = Some(connect()?);
        }
        match client.as_mut().map(|c| c.call(req)) {
            Some(Ok(res)) => return Ok(res),
            // The service was restarted. Connect again and repeat once.
            _ => *client = None,
        }
    }
    Err("Der Hintergrunddienst antwortet nicht.".into())
}

fn connect() -> Result<Client, String> {
    if let Ok(client) = Client::connect() {
        return Ok(client);
    }
    let started = command().arg("start").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    started.map_err(|e| format!("Der Hintergrunddienst lässt sich nicht starten: {e}"))?;
    Client::connect().map_err(|e| format!("Der Hintergrunddienst läuft nicht: {e}"))
}

pub fn start_service() {
    let _ = connect();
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

/// After an update on Linux. On Windows the installer does this.
pub fn restart() {
    // The program file was replaced, so the path may end in " (deleted)".
    if let Ok(exe) = std::env::current_exe() {
        let path = exe.to_string_lossy();
        let _ = Command::new(path.trim_end_matches(" (deleted)")).spawn();
    }
}

pub fn open(path: &std::path::Path) {
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    let _ = Command::new(program).arg(path).spawn();
}
