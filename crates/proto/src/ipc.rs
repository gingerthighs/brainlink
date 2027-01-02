//! Local link between the background service and everything else on this PC:
//! the MCP bridge, the agent hooks, the CLI and the app.
//!
//! It is a named pipe on Windows and a Unix socket elsewhere, so no port is
//! opened and only the signed-in user gets in. One JSON document per line.

use crate::wire::*;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;

/// Identifies an agent session on this PC.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Caller {
    /// `claude`, `codex`, `opencode`, ...
    #[serde(default)]
    pub kind: String,
    /// The session id from the agent, if the caller knows it (hooks do).
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub cwd: String,
    /// Process ids from the direct parent upwards. Links an MCP bridge to the
    /// session whose hooks run under the same agent process.
    #[serde(default)]
    pub ancestors: Vec<u32>,
    /// Program file of the agent, needed to send messages to Codex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// Folder with the settings of the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<PathBuf>,
    /// What the session is called, if the caller was told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LocalReq {
    Status,
    Join {
        code: String,
        device: String,
    },
    /// Sends a request to the server as the signed-in user.
    Remote {
        req: Req,
    },
    /// The newest message of every chat known on this PC.
    Chats,
    /// Messages of one chat from the local copy, oldest first.
    History {
        conv: String,
        limit: u32,
    },
    /// Keeps the connection open and streams [`LocalRes::Event`].
    Watch,
    SessionStart {
        caller: Caller,
    },
    SessionEnd {
        caller: Caller,
    },
    /// Sent by the MCP bridge. When this connection ends, the agent is gone.
    Attach {
        caller: Caller,
    },
    /// New messages for the session. `human` marks a prompt typed by the user.
    Poll {
        caller: Caller,
        human: bool,
    },
    /// The agent was woken by us, not by its user.
    Woken {
        caller: Caller,
    },
    /// Blocks until a message or a task should wake the session. `busy`: it is
    /// working, and gets to see the news in the middle of that.
    Wait {
        caller: Caller,
        seconds: u64,
        #[serde(default)]
        busy: bool,
    },
    /// Warns if somebody else has claimed one of the files.
    BeforeEdit {
        caller: Caller,
        files: Vec<String>,
    },
    Tool {
        caller: Caller,
        name: String,
        args: serde_json::Value,
    },
    /// Tool definitions, for agents that are connected by a plugin.
    Tools,
    Link {
        cwd: String,
        project: String,
        create: bool,
    },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LocalRes {
    Ok,
    Error {
        message: String,
    },
    Status(Status),
    Remote {
        res: Res,
    },
    Event {
        event: Event,
    },
    Link {
        connected: bool,
    },
    /// Text for the agent. Empty means: nothing to say.
    Text {
        text: String,
    },
    Tools {
        tools: serde_json::Value,
    },
    Messages {
        messages: Vec<Message>,
    },
    /// `Wait` ended without a message.
    Nothing,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub joined: bool,
    pub connected: bool,
    /// `direct`, `relay` or empty.
    pub path: String,
    pub rtt_ms: Option<u32>,
    pub user: String,
    pub owner: bool,
    pub device: String,
    pub vault: PathBuf,
    pub projects: Vec<Project>,
    /// Folders on this PC that Git says nothing about, each with its project.
    /// For repositories there is [`Project::keys`], which is the same everywhere.
    #[serde(default)]
    pub folders: Vec<(String, String)>,
    pub sessions: Vec<Agent>,
    /// Things the user should know, such as a note that cannot be synced.
    pub warnings: Vec<String>,
}

/// `~/.brainlink`, or `BRAINLINK_HOME`.
pub fn home() -> PathBuf {
    if let Some(dir) = std::env::var_os("BRAINLINK_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    user_home().join(".brainlink")
}

pub fn user_home() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Address of the service. It depends on the home folder, so a test instance
/// never talks to the real one.
pub fn address() -> String {
    #[cfg(windows)]
    {
        // One folder, one address, however the path is written.
        let home = home().to_string_lossy().to_lowercase().replace('/', "\\");
        let id = crate::hash(home.trim_end_matches('\\'));
        format!(r"\\.\pipe\brainlink-{}", &id[..16])
    }
    #[cfg(not(windows))]
    {
        home().join("service.sock").to_string_lossy().into_owned()
    }
}

#[cfg(windows)]
type Stream = std::fs::File;
#[cfg(not(windows))]
type Stream = std::os::unix::net::UnixStream;

/// Blocking client. The MCP bridge and the hooks use it without an async
/// runtime, which keeps them at a few megabytes.
pub struct Client {
    reader: BufReader<Stream>,
    writer: Stream,
}

impl Client {
    pub fn connect() -> std::io::Result<Self> {
        let stream = open(&address())?;
        Ok(Self { writer: stream.try_clone()?, reader: BufReader::new(stream) })
    }

    pub fn send(&mut self, req: &LocalReq) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(req)?;
        line.push(b'\n');
        self.writer.write_all(&line)
    }

    pub fn recv(&mut self) -> std::io::Result<LocalRes> {
        let mut line = Vec::new();
        let limit = 2 * MAX_FRAME as u64;
        (&mut self.reader).take(limit).read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(serde_json::from_slice(&line)?)
    }

    pub fn call(&mut self, req: &LocalReq) -> std::io::Result<LocalRes> {
        self.send(req)?;
        self.recv()
    }

    /// Whether the service is older than this program. An update replaces the
    /// files, but a service that is running keeps running.
    pub fn outdated(&mut self) -> std::io::Result<bool> {
        let LocalRes::Status(status) = self.call(&LocalReq::Status)? else { return Ok(false) };
        Ok(crate::version(&status.version) < crate::version(&crate::own_version()))
    }
}

#[cfg(windows)]
fn open(addr: &str) -> std::io::Result<Stream> {
    const PIPE_BUSY: i32 = 231;
    let mut tries = 0;
    loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(addr) {
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) && tries < 100 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            other => return other,
        }
    }
}

#[cfg(not(windows))]
fn open(addr: &str) -> std::io::Result<Stream> {
    Stream::connect(addr)
}
