//! Protocol between the background service and the server.
//!
//! Every request uses its own bidirectional QUIC stream: one JSON document out,
//! one JSON document back. `Subscribe` is the exception: its stream stays open
//! and carries one length-prefixed JSON event after another.

use serde::{Deserialize, Serialize};

pub const ALPN: &[u8] = b"brainlink/1";
/// Upper bound for one request or response.
pub const MAX_FRAME: usize = 8 * 1024 * 1024;
/// Upper bound for one note.
pub const MAX_NOTE: usize = 1024 * 1024;
/// A search hit with a lower score only might have to do with the question.
pub const WEAK_SCORE: f32 = 0.25;
/// Upper bound for one chat message.
pub const MAX_MESSAGE: usize = 16 * 1024;

/// Git position of the author at the time of writing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GitRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

impl GitRef {
    pub fn label(&self) -> String {
        match (&self.branch, &self.commit) {
            (Some(b), Some(c)) => format!("{b}@{}", &c[..c.len().min(8)]),
            (Some(b), None) => b.clone(),
            (None, Some(c)) => c[..c.len().min(8)].to_string(),
            (None, None) => String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Write,
    Admin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Open,
    Doing,
    Blocked,
    Done,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Open => "open",
            TaskState::Doing => "doing",
            TaskState::Blocked => "blocked",
            TaskState::Done => "done",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => TaskState::Open,
            "doing" => TaskState::Doing,
            "blocked" => TaskState::Blocked,
            "done" => TaskState::Done,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    Open,
    Accepted,
    Declined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Req {
    /// The only request an unknown device may send.
    Join {
        code: String,
        device: String,
    },
    Hello,
    Subscribe,

    ProjectList,
    ProjectCreate {
        id: String,
        name: String,
        keys: Vec<String>,
    },
    /// Removes its notes, chats and tasks as well.
    ProjectDelete {
        project: String,
    },
    ProjectAddKeys {
        project: String,
        keys: Vec<String>,
    },
    /// Whether free tasks go to idle agents by themselves.
    ProjectDeal {
        project: String,
        on: bool,
    },
    MemberSet {
        project: String,
        user: String,
        access: Option<Access>,
    },
    InviteCreate {
        user: String,
        owner: bool,
        projects: Vec<(String, Access)>,
        ttl_hours: u32,
    },
    DeviceList,
    DeviceRevoke {
        id: String,
    },

    NoteList {
        project: String,
    },
    NoteGet {
        project: String,
        path: String,
        rev: Option<i64>,
    },
    NotePut {
        project: String,
        path: String,
        base_rev: i64,
        content: String,
        by: String,
        git: GitRef,
    },
    NoteDelete {
        project: String,
        path: String,
        base_rev: i64,
        by: String,
    },
    NoteHistory {
        project: String,
        path: String,
    },
    Search {
        project: String,
        query: String,
        limit: u32,
    },

    AgentRegister {
        key: String,
        kind: String,
        project: String,
        git: GitRef,
        /// What the session is called in its own program.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The key of this session before its real one was known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    AgentState {
        handle: String,
        state: AgentState,
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deaf: Option<bool>,
    },
    AgentList {
        project: Option<String>,
    },

    /// `id` is chosen by the sender, so a retry never posts twice.
    MsgSend {
        id: String,
        from: String,
        to: String,
        body: String,
        git: GitRef,
    },
    MsgSince {
        seq: i64,
        limit: u32,
    },
    MsgHistory {
        conv: String,
        before: Option<i64>,
        limit: u32,
    },
    /// The newest message of every chat.
    Chats,

    TaskList {
        project: String,
        include_done: bool,
    },
    TaskAdd {
        project: String,
        title: String,
        body: String,
        by: String,
        assignee: Option<String>,
        git: GitRef,
    },
    TaskUpdate {
        id: i64,
        state: Option<TaskState>,
        assignee: Option<String>,
        note: Option<String>,
        by: String,
    },

    ProposalList {
        project: String,
    },
    ProposalAdd {
        project: String,
        title: String,
        body: String,
        by: String,
    },
    /// The vote of the person who asks. `None` takes it back.
    ProposalVote {
        id: i64,
        yes: Option<bool>,
    },
    /// Ends the vote early.
    ProposalDecide {
        id: i64,
        accept: bool,
    },

    ClaimAdd {
        project: String,
        paths: Vec<String>,
        by: String,
        reason: String,
        minutes: u32,
        git: GitRef,
    },
    ClaimRelease {
        project: String,
        paths: Vec<String>,
        by: String,
    },
    ClaimList {
        project: String,
    },

    /// What goes on in all projects, for people. `zone` is the distance to UTC
    /// in minutes, so that a day starts when it does for the reader.
    Pulse {
        zone: i32,
    },
    /// The notes of one or all projects and how they are connected.
    Graph {
        project: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Working,
    #[default]
    Idle,
    Gone,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Res {
    Ok,
    Error {
        code: ErrorCode,
        message: String,
    },
    Me(Me),
    Projects {
        projects: Vec<Project>,
    },
    Invite {
        code: String,
        expires: i64,
    },
    Devices {
        devices: Vec<Device>,
    },
    Notes {
        notes: Vec<NoteMeta>,
    },
    Note(Note),
    /// `NotePut` was accepted.
    Saved {
        rev: i64,
    },
    /// `NotePut` or `NoteDelete` was based on an old revision. Merge and retry.
    Stale {
        current: Note,
    },
    Hits {
        hits: Vec<Hit>,
    },
    Agent(Agent),
    Agents {
        agents: Vec<Agent>,
    },
    Message(Message),
    Messages {
        messages: Vec<Message>,
    },
    Task(Task),
    Tasks {
        tasks: Vec<Task>,
    },
    Proposal(Proposal),
    Proposals {
        proposals: Vec<Proposal>,
    },
    Claims {
        granted: bool,
        claims: Vec<Claim>,
    },
    Pulse(Pulse),
    Graph(Graph),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Denied,
    NotFound,
    Invalid,
    Conflict,
    Internal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Sent right after subscribing and whenever the server had to drop events.
    /// The receiver has to compare its state with the server.
    Resync,
    NoteChanged {
        project: String,
        path: String,
        rev: i64,
        deleted: bool,
        by: String,
    },
    Message(Message),
    Agent(Agent),
    Task(Task),
    ClaimsChanged {
        project: String,
    },
    /// Projects, their members or their proposals.
    ProjectsChanged,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Me {
    pub user: String,
    pub owner: bool,
    pub device: String,
    pub projects: Vec<Project>,
    pub head: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub access: Access,
    /// Git identities (`remote:host/owner/repo` or `root:<commit>`).
    pub keys: Vec<String>,
    #[serde(default)]
    pub members: Vec<(String, Access)>,
    /// Free tasks go to idle agents by themselves. `None`: an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deal: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub user: String,
    pub name: String,
    pub last_seen: i64,
    pub online: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteMeta {
    pub path: String,
    pub rev: i64,
    pub hash: String,
    pub deleted: bool,
    pub updated: i64,
    pub by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    #[serde(flatten)]
    pub meta: NoteMeta,
    pub content: String,
    #[serde(default)]
    pub git: GitRef,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hit {
    pub path: String,
    pub heading: String,
    pub snippet: String,
    pub score: f32,
    pub by: String,
    pub updated: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Agent {
    /// Identifies the session for good: `user/kind-number`. Nobody has to read
    /// it, people and agents see `name` and `address`.
    pub handle: String,
    /// What the session is called in its own program, or empty.
    #[serde(default)]
    pub name: String,
    /// How to write to it: `anna/login-rework`, made from the name.
    #[serde(default)]
    pub address: String,
    /// Cannot be woken now. It reads messages with its next prompt.
    #[serde(default)]
    pub deaf: bool,
    pub kind: String,
    pub project: String,
    pub device: String,
    pub state: AgentState,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub git: GitRef,
    pub seen: i64,
}

impl Agent {
    pub fn address(&self) -> &str {
        if self.address.is_empty() { &self.handle } else { &self.address }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub seq: i64,
    pub id: String,
    /// `#project`, `#project/topic` or `a|b` for a private chat.
    pub conv: String,
    /// A user (`anna`) or an agent (`anna/claude-1`).
    pub from: String,
    pub body: String,
    pub at: i64,
    #[serde(default)]
    pub mentions: Vec<String>,
    #[serde(default)]
    pub git: GitRef,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: i64,
    pub project: String,
    pub title: String,
    pub body: String,
    pub state: TaskState,
    pub assignee: Option<String>,
    pub by: String,
    pub updated: i64,
    #[serde(default)]
    pub git: GitRef,
}

/// Something that gets built if enough people are for it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proposal {
    pub id: i64,
    pub project: String,
    pub title: String,
    pub body: String,
    pub by: String,
    pub state: ProposalState,
    /// Who voted, and whether for it.
    pub votes: Vec<(String, bool)>,
    /// How many people have a vote.
    pub voters: u32,
    pub created: i64,
    pub updated: i64,
    /// Somebody who did not wait for the votes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    /// What an accepted proposal turned into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<i64>,
}

impl Proposal {
    /// Votes for and against it.
    pub fn count(&self) -> (u32, u32) {
        let yes = self.votes.iter().filter(|(_, yes)| *yes).count() as u32;
        (yes, self.votes.len() as u32 - yes)
    }

    /// Votes it takes: more than half.
    pub fn needed(&self) -> u32 {
        self.voters / 2 + 1
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claim {
    pub path: String,
    pub by: String,
    pub reason: String,
    pub expires: i64,
    #[serde(default)]
    pub git: GitRef,
}

/// Days covered by [`Beat::days`].
pub const PULSE_DAYS: usize = 21;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pulse {
    pub people: Vec<Person>,
    pub projects: Vec<Beat>,
    /// Newest first.
    pub moments: Vec<Moment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Person {
    pub name: String,
    pub owner: bool,
    pub online: bool,
    pub seen: i64,
}

/// A project in numbers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Beat {
    pub project: String,
    pub notes: u32,
    pub messages: u32,
    /// Open, doing, blocked, done.
    pub tasks: [u32; 4],
    /// Changed notes and messages per day, today last.
    pub days: Vec<u32>,
    pub last: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Moment {
    pub project: String,
    pub at: i64,
    pub by: String,
    #[serde(flatten)]
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum What {
    Note { path: String, new: bool, deleted: bool },
    Task { id: i64, title: String, state: TaskState },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<GraphLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNode {
    pub project: String,
    pub path: String,
    pub title: String,
    pub words: u32,
    pub created: i64,
    pub updated: i64,
    pub by: String,
}

/// Positions in [`Graph::nodes`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphLink {
    pub a: u32,
    pub b: u32,
    /// Set if the notes do not mention each other but are about the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<f32>,
}
