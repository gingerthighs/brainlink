//! The background service: one per PC, shared by all agents and the app.

use crate::git::Repo;
use crate::net::Net;
use crate::store::Store;
use anyhow::{Context, Result, bail};
use brainlink_proto::ipc::{Caller, Status};
use brainlink_proto::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{Notify, broadcast};

/// Agents may wake another one this often per hour, unless a person says
/// something. It stops two agents from thanking each other all night.
const MAX_WAKES: usize = 12;
const HOUR: i64 = 3_600_000;
/// An agent that stops in the middle of a task is reminded after this time.
const REMIND_AFTER: i64 = 10 * 60_000;
/// How often names and forgotten tasks are looked at.
const ROUND: Duration = Duration::from_secs(10);
/// Files an agent edits are claimed for this long.
const EDIT_CLAIM_MINUTES: u32 = 30;

pub struct Service {
    pub home: PathBuf,
    pub vault: PathBuf,
    pub net: Net,
    store: Mutex<Store>,
    me: Mutex<Option<Me>>,
    pub sessions: Mutex<Vec<Session>>,
    claims: Mutex<HashMap<String, Vec<Claim>>>,
    /// Unfinished tasks per project.
    tasks: Mutex<HashMap<String, Vec<Task>>>,
    /// All agents by handle, also those that ended: messages carry their names.
    agents: Mutex<HashMap<String, Agent>>,
    warnings: Mutex<BTreeMap<String, String>>,
    /// Agents that wrote a note which is not sent yet.
    pub authors: Mutex<HashMap<(String, String), (String, GitRef)>>,
    pub sync_lock: tokio::sync::Mutex<()>,
    state_lock: tokio::sync::Mutex<()>,
    open_lock: tokio::sync::Mutex<()>,
    dirty: Mutex<HashSet<String>>,
    dirty_signal: Notify,
    /// Events for the app. `None` means the connection state changed.
    pub events: broadcast::Sender<Option<Event>>,
    /// Rings when a message arrived or a waiting hook was replaced.
    pub bell: Notify,
    pub joined: Notify,
    pub stop: Notify,
}

#[derive(Debug, Clone, Default)]
pub struct Session {
    /// `kind:session-id`, stable when a session is resumed.
    pub key: String,
    /// An earlier key, until the server knows the new one.
    pub was: Option<String>,
    pub kind: String,
    /// `None` until the server was reachable once.
    pub handle: Option<String>,
    pub name: Option<String>,
    pub project: String,
    pub cwd: PathBuf,
    pub ancestors: Vec<u32>,
    pub program: Option<String>,
    pub config: PathBuf,
    pub state: AgentState,
    pub note: String,
    pub git: GitRef,
    /// Last chat message this session has seen.
    pub cursor: i64,
    /// When other agents woke it since a person last said something.
    pub wakes: Vec<i64>,
    /// Number of the newest waiting hook. Older ones give up.
    pub waiter: u64,
    /// Hooks that wait right now. Without one, nothing can wake the session.
    pub listening: u32,
    /// The last thing the server heard about that.
    pub deaf: Option<bool>,
    /// Codex did not take the last message.
    pub refused: bool,
    /// Tasks it was told about, with the version it has seen.
    pub told: HashMap<i64, i64>,
    pub warned: HashSet<String>,
    pub active: i64,
}

/// An agent with an open session, for the time after a restart.
#[derive(serde::Serialize, serde::Deserialize)]
struct Running {
    caller: Caller,
    /// When each of its `ancestors` started.
    started: Vec<Option<u64>>,
}

impl Service {
    pub async fn new(home: PathBuf) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&home)?;
        #[cfg(unix)]
        std::fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let store = Store::open(&home.join("state.db"))?;
        let me = store.get("me")?.and_then(|t| serde_json::from_str(&t).ok());
        let vault = match std::env::var_os("BRAINLINK_VAULT").filter(|v| !v.is_empty()) {
            Some(dir) => dir.into(),
            None => match store.get("vault")? {
                Some(dir) => dir.into(),
                None => ipc::user_home().join("BrainLink"),
            },
        };
        let net = Net::new(&home).await?;
        Ok(Arc::new(Self {
            home,
            vault,
            net,
            store: Mutex::new(store),
            me: Mutex::new(me),
            sessions: Mutex::default(),
            claims: Mutex::default(),
            tasks: Mutex::default(),
            agents: Mutex::default(),
            warnings: Mutex::default(),
            authors: Mutex::default(),
            sync_lock: tokio::sync::Mutex::new(()),
            state_lock: tokio::sync::Mutex::new(()),
            open_lock: tokio::sync::Mutex::new(()),
            dirty: Mutex::default(),
            dirty_signal: Notify::new(),
            events: broadcast::channel(256).0,
            bell: Notify::new(),
            joined: Notify::new(),
            stop: Notify::new(),
        }))
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap()
    }

    pub fn me(&self) -> Option<Me> {
        self.me.lock().unwrap().clone()
    }

    pub fn user(&self) -> String {
        self.me.lock().unwrap().as_ref().map(|m| m.user.clone()).unwrap_or_else(|| "me".into())
    }

    pub fn set_me(&self, mut me: Me) -> Result<()> {
        // A project id becomes a folder name. The server may belong to somebody
        // else, so it must not be able to choose any other path.
        me.projects.retain(|p| rules::check_id(&p.id).is_ok());
        self.store().set("me", &serde_json::to_string(&me)?)?;
        *self.me.lock().unwrap() = Some(me);
        Ok(())
    }

    /// Like [`Net::request`], but an error from the server is an `Err` here.
    pub async fn ask(&self, req: &Req) -> Result<Res> {
        match self.net.request(req).await? {
            Res::Error { message, .. } => bail!(message),
            res => Ok(res),
        }
    }

    pub fn warn(&self, key: &str, message: Option<String>) {
        let mut warnings = self.warnings.lock().unwrap();
        match message {
            Some(m) => drop(warnings.insert(key.into(), m)),
            None => drop(warnings.remove(key)),
        }
    }

    pub fn mark_dirty(&self, project: &str) {
        self.dirty.lock().unwrap().insert(project.to_string());
        self.dirty_signal.notify_one();
    }

    pub fn status(&self) -> Status {
        let me = self.me();
        let (path, rtt_ms) = self.net.path();
        let folders = self.store().links().unwrap_or_default();
        let sessions = self.sessions.lock().unwrap();
        let agents = self.agents.lock().unwrap();
        Status {
            version: env!("CARGO_PKG_VERSION").into(),
            joined: self.net.joined(),
            connected: self.net.connected(),
            path,
            rtt_ms,
            user: self.user(),
            owner: me.as_ref().is_some_and(|m| m.owner),
            device: me.as_ref().map(|m| m.device.clone()).unwrap_or_default(),
            vault: self.vault.clone(),
            projects: me.map(|m| m.projects).unwrap_or_default(),
            folders,
            sessions: sessions
                .iter()
                .filter_map(|s| {
                    let handle = s.handle.clone()?;
                    Some(Agent {
                        address: agents.get(&handle).map(|a| a.address.clone()).unwrap_or_default(),
                        name: s.name.clone().unwrap_or_default(),
                        handle,
                        kind: s.kind.clone(),
                        project: s.project.clone(),
                        device: String::new(),
                        state: s.state,
                        note: s.note.clone(),
                        git: s.git.clone(),
                        seen: s.active,
                        deaf: self.deaf(s),
                    })
                })
                .collect(),
            warnings: self.warnings.lock().unwrap().values().cloned().collect(),
        }
    }

    // --- background work ---------------------------------------------------

    pub async fn run_connection(self: Arc<Self>) {
        let mut pause = 1;
        loop {
            if !self.net.joined() {
                self.joined.notified().await;
            }
            let started = std::time::Instant::now();
            if !self.net.connected()
                && let Err(e) = self.net.connect().await
            {
                self.warn("#net", Some(format!("server not reachable: {e:#}")));
            }
            if self.net.connected() {
                self.warn("#net", None);
                let _ = self.events.send(None);
                if let Err(e) = self.online().await {
                    self.warn("#net", Some(format!("connection lost: {e:#}")));
                }
                self.net.disconnect();
                let _ = self.events.send(None);
            }
            pause = if started.elapsed() > Duration::from_secs(60) { 1 } else { (pause * 2).min(60) };
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(pause)) => {}
                _ = self.joined.notified() => {}
            }
        }
    }

    async fn online(self: &Arc<Self>) -> Result<()> {
        let mut events = self.net.subscribe().await?;
        loop {
            let event = events.next().await?;
            match &event {
                Event::Resync => self.resync().await?,
                Event::NoteChanged { project, .. } if !self.project_ids().contains(project) => {}
                Event::NoteChanged { project, path, rev, .. } => {
                    let (me, project, path, rev) = (self.clone(), project.clone(), path.clone(), *rev);
                    tokio::spawn(async move {
                        let _ = me.sync_remote(&project, &path, rev).await;
                    });
                }
                Event::Message(m) => {
                    if self.store().add_message(m)? {
                        self.bell.notify_waiters();
                    }
                }
                Event::ClaimsChanged { project } => self.load_claims(project).await?,
                Event::ProjectsChanged => {
                    let before: Vec<String> = self.project_ids();
                    self.load_me().await?;
                    for project in self.project_ids().iter().filter(|p| !before.contains(p)) {
                        self.load_claims(project).await?;
                        self.load_tasks(project).await?;
                        self.spawn_full_sync(project);
                    }
                }
                Event::Agent(agent) => self.meet(agent),
                Event::Task(task) => {
                    self.put_task(task);
                    self.bell.notify_waiters();
                }
            }
            let _ = self.events.send(Some(event));
        }
    }

    async fn load_me(&self) -> Result<Me> {
        let Res::Me(me) = self.ask(&Req::Hello).await? else { bail!("unexpected answer") };
        let before = self.project_ids();
        self.set_me(me.clone())?;
        for project in before.iter().filter(|p| me.projects.iter().all(|now| now.id != **p)) {
            let moved = self.retire(project).await;
            let text = match moved {
                Ok(Some(dir)) => {
                    format!("{project}: no longer on the server, your copy of the notes is in {}", dir.display())
                }
                Ok(None) => continue,
                Err(e) => format!("{project}: no longer on the server, but the folder could not be moved: {e:#}"),
            };
            self.warn(&format!("{project}#gone"), Some(text));
        }
        Ok(me)
    }

    pub fn project_ids(&self) -> Vec<String> {
        self.me().map(|m| m.projects.into_iter().map(|p| p.id).collect()).unwrap_or_default()
    }

    async fn load_claims(&self, project: &str) -> Result<()> {
        if let Res::Claims { claims, .. } = self.ask(&Req::ClaimList { project: project.into() }).await? {
            self.claims.lock().unwrap().insert(project.into(), claims);
        }
        Ok(())
    }

    async fn load_tasks(&self, project: &str) -> Result<()> {
        let req = Req::TaskList { project: project.into(), include_done: false };
        if let Res::Tasks { tasks } = self.ask(&req).await? {
            self.tasks.lock().unwrap().insert(project.into(), tasks);
        }
        Ok(())
    }

    fn put_task(&self, task: &Task) {
        let mut tasks = self.tasks.lock().unwrap();
        let list = tasks.entry(task.project.clone()).or_default();
        list.retain(|t| t.id != task.id);
        if task.state != TaskState::Done {
            list.push(task.clone());
        }
    }

    fn meet(&self, agent: &Agent) {
        self.agents.lock().unwrap().insert(agent.handle.clone(), agent.clone());
    }

    pub fn agent(&self, handle: &str) -> Option<Agent> {
        self.agents.lock().unwrap().get(handle).cloned()
    }

    pub fn agents(&self) -> Vec<Agent> {
        self.agents.lock().unwrap().values().cloned().collect()
    }

    /// What people and agents call this agent or person.
    pub fn address(&self, party: &str) -> String {
        self.agent(party).map(|a| a.address().to_string()).unwrap_or_else(|| party.into())
    }

    fn spawn_full_sync(self: &Arc<Self>, project: &str) {
        let (me, project) = (self.clone(), project.to_string());
        tokio::spawn(async move {
            let result = me.sync_full(&project).await;
            me.warn(&format!("{project}#sync"), result.err().map(|e| format!("{project}: sync failed: {e:#}")));
        });
    }

    /// Runs after every connect and whenever events may have been missed.
    async fn resync(self: &Arc<Self>) -> Result<()> {
        let me = self.load_me().await?;
        let mut seq = self.store().last_seq()?;
        if seq == 0 {
            seq = (me.head - 300).max(0);
        }
        loop {
            let Res::Messages { messages } = self.ask(&Req::MsgSince { seq, limit: 200 }).await? else { break };
            for m in &messages {
                self.store().add_message(m)?;
            }
            match messages.last() {
                Some(m) => seq = m.seq,
                None => break,
            }
        }
        let queued = self.store().queued()?;
        for (n, req) in queued {
            // A refused message will not get better by trying again.
            match self.net.request(&req).await? {
                Res::Error { message, .. } => self.warn("#outbox", Some(format!("message not delivered: {message}"))),
                Res::Message(m) => drop(self.store().add_message(&m)?),
                _ => {}
            }
            self.store().unqueue(n)?;
        }
        if let Res::Agents { agents } = self.ask(&Req::AgentList { project: None }).await? {
            *self.agents.lock().unwrap() = agents.into_iter().map(|a| (a.handle.clone(), a)).collect();
        }
        let keys: Vec<String> = self.sessions.lock().unwrap().iter().map(|s| s.key.clone()).collect();
        for key in keys {
            if let Err(e) = self.register(&key).await {
                self.warn("#agents", Some(format!("agent not registered: {e:#}")));
            }
        }
        for project in &me.projects {
            self.load_claims(&project.id).await?;
            self.load_tasks(&project.id).await?;
            self.spawn_full_sync(&project.id);
        }
        self.bell.notify_waiters();
        Ok(())
    }

    /// Watches the vault and sends changes once things calm down.
    pub async fn run_watcher(self: Arc<Self>) -> Result<()> {
        use notify::{RecursiveMode, Watcher};
        std::fs::create_dir_all(&self.vault)?;
        let root = self.vault.canonicalize()?;
        let (me, base) = (Arc::downgrade(&self), root.clone());
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Some(me) = me.upgrade() else { return };
            match event {
                Ok(event) if matches!(event.kind, notify::EventKind::Access(_)) => {}
                Ok(event) => {
                    for path in &event.paths {
                        let Ok(rel) = path.strip_prefix(&base) else { continue };
                        // Our own temporary files end in .tmp and start with a dot.
                        let hidden = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
                        if let Some(project) = rel.components().next().filter(|_| !hidden) {
                            me.mark_dirty(&project.as_os_str().to_string_lossy());
                        }
                    }
                }
                // Events were lost, so look at everything.
                Err(_) => me.project_ids().iter().for_each(|p| me.mark_dirty(p)),
            }
        })?;
        watcher.watch(&root, RecursiveMode::Recursive)?;
        loop {
            self.dirty_signal.notified().await;
            // Editors save in several steps. Wait for a quiet moment, but not forever.
            for _ in 0..10 {
                let more = tokio::time::timeout(Duration::from_millis(300), self.dirty_signal.notified()).await;
                if more.is_err() {
                    break;
                }
            }
            let projects: Vec<String> = self.dirty.lock().unwrap().drain().collect();
            if !self.net.connected() {
                continue; // The reconnect compares everything anyway.
            }
            let known = self.project_ids();
            for project in projects.iter().filter(|p| known.contains(p)) {
                let result = self.sync_local(project).await;
                self.warn(&format!("{project}#sync"), result.err().map(|e| format!("{project}: {e:#}")));
            }
        }
    }

    // --- projects ----------------------------------------------------------

    /// Finds the project for a folder: an explicit link, or the Git remote.
    pub fn project_for(&self, cwd: &Path) -> Option<String> {
        let projects = self.me()?.projects;
        for dir in cwd.ancestors() {
            if let Ok(Some(project)) = self.store().link(&dir.to_string_lossy()) {
                return projects.iter().any(|p| p.id == project).then_some(project);
            }
            if dir.join(".git").exists() {
                break;
            }
        }
        let keys = Repo::find(cwd)?.keys();
        projects.into_iter().find(|p| p.keys.iter().any(|k| keys.contains(k))).map(|p| p.id)
    }

    /// Links a folder to a project and creates the project if asked to.
    pub async fn link(&self, cwd: &Path, project: &str, create: bool) -> Result<String> {
        let repo = Repo::find(cwd);
        let keys = repo.as_ref().map(Repo::keys).unwrap_or_default();
        let id = rules::slug(project).context("project name needs letters or digits")?;
        if create && !self.project_ids().contains(&id) {
            let req = Req::ProjectCreate { id: id.clone(), name: project.into(), keys: keys.clone() };
            self.ask(&req).await?;
        } else if !keys.is_empty() {
            self.ask(&Req::ProjectAddKeys { project: id.clone(), keys: keys.clone() }).await?;
        }
        if keys.is_empty() {
            let root = repo.map(|r| r.root).unwrap_or_else(|| cwd.to_path_buf());
            self.store().set_link(&root.to_string_lossy(), &id)?;
        }
        self.load_me().await?;
        Ok(id)
    }

    // --- sessions ----------------------------------------------------------

    /// Finds the session of a caller. Hooks know their session id. The MCP
    /// bridge does not, but its parent is the agent process, which is also
    /// above the hooks of that session.
    pub fn find(&self, caller: &Caller) -> Option<Session> {
        let sessions = self.sessions.lock().unwrap();
        if let Some(id) = &caller.session {
            let key = format!("{}:{id}", caller.kind);
            return sessions.iter().find(|s| s.key == key).cloned();
        }
        let agent = caller.ancestors.first()?;
        sessions.iter().filter(|s| s.ancestors.contains(agent)).max_by_key(|s| s.active).cloned()
    }

    pub fn update(&self, key: &str, change: impl FnOnce(&mut Session)) {
        if let Some(s) = self.sessions.lock().unwrap().iter_mut().find(|s| s.key == key) {
            change(s);
        }
    }

    /// Opens a session, or returns `None` if its folder has no project.
    pub async fn open(&self, caller: &Caller) -> Result<Option<Session>> {
        // Hooks of one event run at the same time. The first one registers.
        let _guard = self.open_lock.lock().await;
        let cwd = PathBuf::from(&caller.cwd);
        if let Some(mut s) = self.find(caller) {
            let project = self.project_for(&cwd).unwrap_or(s.project.clone());
            if caller.session.is_none() || project == s.project {
                if caller.session.is_some() {
                    s.ancestors = caller.ancestors.clone();
                    s.program = caller.program.clone().or(s.program);
                    let mut other = false;
                    self.update(&s.key, |old| {
                        other = old.ancestors != s.ancestors;
                        old.ancestors = s.ancestors.clone();
                        old.program = s.program.clone();
                    });
                    // Resumed in another process.
                    if other {
                        self.keep(&s)?;
                    }
                }
                if caller.name.is_some() && caller.name != s.name {
                    self.rename(&s.key, caller.name.clone()).await;
                }
                return Ok(Some(s));
            }
            self.close(&s.key).await;
        }
        let Some(project) = self.project_for(&cwd) else { return Ok(None) };
        let id = match &caller.session {
            Some(id) => id.clone(),
            // An agent without hooks: one session per agent process.
            None => format!("pid-{}-{}", caller.ancestors.first().unwrap_or(&0), now_ms() / 86_400_000),
        };
        let key = format!("{}:{id}", caller.kind);
        let mut known = self.store().session(&key)?.filter(|(_, p, _)| *p == project);
        // A tool call may have come before the first hook, and did not know the
        // session. That was this one, so it keeps its handle and its messages.
        let mut was = None;
        if let Some(early) = self.early(caller) {
            if known.is_none() && early.project == project {
                known = early.handle.clone().map(|h| (h, project.clone(), early.cursor));
                was = Some(early.key.clone());
                self.sessions.lock().unwrap().retain(|s| s.key != early.key);
            } else {
                self.close(&early.key).await;
            }
        }
        let cursor = match &known {
            Some((.., cursor)) => *cursor,
            None => self.store().last_seq()?,
        };
        let config = caller.config.clone().unwrap_or_else(|| crate::setup::config_dir(&caller.kind));
        let name = caller.name.clone().or(crate::names::look_up(&caller.kind, &id, &caller.ancestors, &config).name);
        let session = Session {
            key: key.clone(),
            was,
            kind: caller.kind.clone(),
            handle: known.map(|k| k.0),
            name,
            project,
            git: Repo::find(&cwd).map(|r| r.position()).unwrap_or_default(),
            cwd,
            ancestors: caller.ancestors.clone(),
            program: caller.program.clone(),
            config,
            state: AgentState::Idle,
            cursor,
            active: now_ms(),
            ..Default::default()
        };
        {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.retain(|s| s.key != key);
            sessions.push(session);
        }
        if self.net.connected() {
            self.register(&key).await?;
        }
        Ok(self.sessions.lock().unwrap().iter().find(|s| s.key == key).cloned())
    }

    /// Writes down what it takes to open this session again after a restart.
    fn keep(&self, s: &Session) -> Result<()> {
        let caller = Caller {
            kind: s.kind.clone(),
            session: s.key.split_once(':').map(|(_, id)| id.to_string()),
            cwd: s.cwd.to_string_lossy().into_owned(),
            ancestors: s.ancestors.clone(),
            program: s.program.clone(),
            config: Some(s.config.clone()),
            name: s.name.clone(),
        };
        let started = s.ancestors.iter().map(|pid| crate::sys::started(*pid)).collect();
        self.store().set_agent(&s.key, Some(&serde_json::to_string(&Running { caller, started })?))
    }

    /// An agent is still there after a restart of the service, but does not say
    /// for which sessions. Codex has no hook that waits, so without this nobody
    /// could reach it until its user types something.
    pub async fn back(&self, caller: &Caller) -> Result<()> {
        let Some(agent) = caller.ancestors.first() else { return Ok(()) };
        let started = crate::sys::started(*agent);
        let known: Vec<Running> =
            self.store().agents()?.iter().filter_map(|text| serde_json::from_str(text).ok()).collect();
        for old in known {
            // The system gives the number of a process to another one later.
            let same = old.caller.ancestors.iter().zip(&old.started).any(|(pid, at)| pid == agent && *at == started);
            if same && started.is_some() && old.caller.kind == caller.kind {
                self.open(&old.caller).await?;
            }
        }
        self.bell.notify_waiters();
        Ok(())
    }

    fn early(&self, caller: &Caller) -> Option<Session> {
        caller.session.as_ref()?;
        let starts: Vec<String> = caller.ancestors.iter().map(|pid| format!("{}:pid-{pid}-", caller.kind)).collect();
        let sessions = self.sessions.lock().unwrap();
        sessions.iter().find(|s| starts.iter().any(|start| s.key.starts_with(start))).cloned()
    }

    async fn register(&self, key: &str) -> Result<()> {
        let Some(s) = self.sessions.lock().unwrap().iter().find(|s| s.key == key).cloned() else { return Ok(()) };
        let req = Req::AgentRegister {
            key: s.key,
            kind: s.kind,
            project: s.project.clone(),
            git: s.git,
            name: s.name,
            was: s.was,
        };
        let Res::Agent(agent) = self.ask(&req).await? else { bail!("unexpected answer") };
        self.meet(&agent);
        self.update(key, |s| {
            s.handle = Some(agent.handle.clone());
            (s.was, s.deaf) = (None, None);
        });
        self.store().set_session(key, &agent.handle, &s.project, s.cursor)?;
        if let Some(now) = self.sessions.lock().unwrap().iter().find(|s| s.key == key).cloned() {
            self.keep(&now)?;
        }
        if s.state != AgentState::Idle || !s.note.is_empty() {
            let note = Some(s.note).filter(|n| !n.is_empty());
            let req = Req::AgentState { handle: agent.handle, state: s.state, note, name: None, deaf: None };
            self.ask(&req).await?;
        }
        Ok(())
    }

    pub async fn rename(&self, key: &str, name: Option<String>) {
        self.update(key, |s| {
            s.name = name;
            s.deaf = None;
        });
        self.report(key).await;
    }

    /// Nothing can wake this session now.
    fn deaf(&self, s: &Session) -> bool {
        // A working agent looks for news at the end of its turn at the latest.
        if s.state == AgentState::Working {
            return false;
        }
        let by_queue = s.kind == "codex" && !s.key.contains(":pid-") && !s.refused;
        // Between two hooks there is always a short gap.
        let quiet = s.listening == 0 && !by_queue && now_ms() - s.active > 5_000;
        quiet || s.wakes.iter().filter(|at| **at > now_ms() - HOUR).count() >= MAX_WAKES
    }

    /// Tells the server the name of a session and whether it can be woken.
    async fn report(&self, key: &str) {
        let Some(s) = self.sessions.lock().unwrap().iter().find(|s| s.key == key).cloned() else { return };
        let deaf = self.deaf(&s);
        let Some(handle) = s.handle.filter(|_| self.net.connected() && s.deaf != Some(deaf)) else { return };
        let _order = self.state_lock.lock().await;
        let req = Req::AgentState { handle, state: s.state, note: None, name: s.name, deaf: Some(deaf) };
        if let Ok(Res::Agent(agent)) = self.ask(&req).await {
            self.meet(&agent);
            self.update(key, |s| s.deaf = Some(deaf));
        }
    }

    /// Notices new names, and agents that left something undone.
    pub async fn run_rounds(self: Arc<Self>) {
        loop {
            tokio::time::sleep(ROUND).await;
            let sessions = self.sessions.lock().unwrap().clone();
            for s in &sessions {
                let (_, id) = s.key.split_once(':').unwrap_or_default();
                let known = crate::names::look_up(&s.kind, id, &s.ancestors, &s.config);
                // No hook runs when somebody interrupts an agent.
                if let Some((idle, since)) = known.idle
                    && idle == (s.state == AgentState::Working)
                    && since.max(s.active) < now_ms() - ROUND.as_millis() as i64
                {
                    self.set_state(&s.key, if idle { AgentState::Idle } else { AgentState::Working }, None);
                }
                if known.name.is_some() && known.name != s.name {
                    self.rename(&s.key, known.name).await;
                } else {
                    self.report(&s.key).await;
                }
            }
            if sessions.iter().any(|s| s.kind == "codex" || !self.duties(s).is_empty()) {
                self.bell.notify_waiters();
            }
        }
    }

    /// Ends a session: others see it leave, and its claims are free again.
    pub async fn close(&self, key: &str) {
        let Some(s) = ({
            let mut sessions = self.sessions.lock().unwrap();
            sessions.iter().position(|s| s.key == key).map(|i| sessions.remove(i))
        }) else {
            return;
        };
        self.bell.notify_waiters();
        let _ = self.store().set_agent(key, None);
        if let Some(handle) = s.handle {
            let _ = self.store().set_session(key, &handle, &s.project, s.cursor);
            let release = Req::ClaimRelease { project: s.project, paths: vec![], by: handle.clone() };
            let _ = self.ask(&release).await;
            let _order = self.state_lock.lock().await;
            let gone = Req::AgentState { handle, state: AgentState::Gone, note: None, name: None, deaf: None };
            let _ = self.ask(&gone).await;
        }
    }

    /// The agent process with this id ended.
    pub async fn process_ended(&self, pid: u32) {
        let keys: Vec<String> = {
            let sessions = self.sessions.lock().unwrap();
            sessions.iter().filter(|s| s.ancestors.contains(&pid)).map(|s| s.key.clone()).collect()
        };
        for key in keys {
            self.close(&key).await;
        }
    }

    /// Returns at once. The server hears about it in the background, in order.
    pub fn set_state(self: &Arc<Self>, key: &str, state: AgentState, note: Option<String>) {
        let mut handle = None;
        self.update(key, |s| {
            s.active = now_ms();
            s.git = Repo::find(&s.cwd).map(|r| r.position()).unwrap_or_default();
            if s.state != state || note.is_some() {
                handle = s.handle.clone();
            }
            s.state = state;
            if let Some(note) = &note {
                s.note = note.clone();
            }
        });
        if let Some(handle) = handle {
            let me = self.clone();
            tokio::spawn(async move {
                let _order = me.state_lock.lock().await;
                let _ = me.ask(&Req::AgentState { handle, state, note, name: None, deaf: None }).await;
            });
        }
    }

    // --- messages ----------------------------------------------------------

    /// Unseen messages for a session: private ones, its project's group chat
    /// and mentions elsewhere.
    pub fn pending(&self, s: &Session) -> Result<Vec<Message>> {
        let me = s.handle.as_deref().unwrap_or("");
        let mut list = self.store().messages_after(s.cursor)?;
        list.retain(|m| {
            m.from != me
                && match rules::parse_conv(&m.conv) {
                    Ok(rules::Conv::Private(a, b)) => a == me || b == me,
                    Ok(rules::Conv::Group { project }) => {
                        project == s.project || rules::wakes(&m.conv, &m.from, &m.mentions, me)
                    }
                    Err(_) => false,
                }
        });
        Ok(list)
    }

    /// Hands unseen messages to a session and marks them as seen.
    pub fn take(&self, key: &str) -> Result<Vec<Message>> {
        let Some(s) = self.sessions.lock().unwrap().iter().find(|s| s.key == key).cloned() else {
            return Ok(Vec::new());
        };
        let list = self.pending(&s)?;
        let cursor = self.store().last_seq()?.max(s.cursor);
        self.update(key, |s| s.cursor = cursor);
        if let Some(handle) = &s.handle {
            self.store().set_session(key, handle, &s.project, cursor)?;
        }
        Ok(list)
    }

    /// Tasks that wait for this session: new ones, and those it left undone.
    fn duties(&self, s: &Session) -> Vec<Task> {
        let Some(me) = s.handle.as_deref() else { return Vec::new() };
        let tasks = self.tasks.lock().unwrap();
        let mine = tasks.get(&s.project).into_iter().flatten().filter(|t| t.assignee.as_deref() == Some(me));
        let stopped = s.state == AgentState::Idle && s.active < now_ms() - REMIND_AFTER;
        mine.filter(|t| s.told.get(&t.id) != Some(&t.updated))
            .filter(|t| t.state == TaskState::Open || t.state == TaskState::Doing && stopped)
            .cloned()
            .collect()
    }

    /// What justifies waking the session, if it still may be woken.
    pub fn wake(&self, key: &str) -> Result<Option<String>> {
        let Some(s) = self.sessions.lock().unwrap().iter().find(|s| s.key == key).cloned() else {
            return Ok(None);
        };
        let me = s.handle.as_deref().unwrap_or("");
        let mut calls = self.pending(&s)?;
        calls.retain(|m| rules::wakes(&m.conv, &m.from, &m.mentions, me));
        let duties = self.duties(&s);
        if calls.is_empty() && duties.is_empty() {
            return Ok(None);
        }
        let now = now_ms();
        let mut wakes: Vec<i64> = s.wakes.iter().copied().filter(|at| *at > now - HOUR).collect();
        // Somebody who writes by hand is there, and wants an answer.
        let person = calls.iter().any(|m| !m.from.contains('/') && m.from != rules::SERVER)
            || duties.iter().any(|t| !t.by.contains('/'));
        if person {
            wakes.clear();
        } else if wakes.len() >= MAX_WAKES {
            let name = self.address(me);
            let text = format!("{name} was woken {MAX_WAKES} times in an hour without you and now takes a break");
            self.warn(&format!("{key}#wakes"), Some(text));
            return Ok(None);
        }
        wakes.push(now);
        self.warn(&format!("{key}#wakes"), None);
        self.update(key, |s| {
            s.wakes = wakes;
            s.told.extend(duties.iter().map(|t| (t.id, t.updated)));
        });
        Ok(Some(crate::tools::format_news(self, &self.take(key)?, &duties)))
    }

    /// A hook of this session waits until the result is dropped.
    pub fn listen(self: &Arc<Self>, key: &str) -> Listening {
        let mut reported = None;
        self.update(key, |s| {
            s.listening += 1;
            reported = s.deaf;
        });
        if reported != Some(false) {
            let (me, key) = (self.clone(), key.to_string());
            tokio::spawn(async move { me.report(&key).await });
        }
        Listening(self.clone(), key.into())
    }

    /// Waits until the session should wake up. Only the newest waiter counts.
    pub async fn wait(&self, key: &str, limit: Duration) -> Result<Option<String>> {
        let mut number = 0;
        self.update(key, |s| {
            s.waiter += 1;
            number = s.waiter;
        });
        self.bell.notify_waiters();
        let end = tokio::time::Instant::now() + limit;
        loop {
            let bell = self.bell.notified();
            tokio::pin!(bell);
            // Listen first, then look: nothing can slip through in between.
            bell.as_mut().enable();
            let current = self.sessions.lock().unwrap().iter().find(|s| s.key == key).map(|s| s.waiter);
            if current != Some(number) {
                return Ok(None);
            }
            if let Some(text) = self.wake(key)? {
                return Ok(Some(text));
            }
            if tokio::time::timeout_at(end, bell).await.is_err() {
                return Ok(None);
            }
        }
    }

    /// Codex has no hook that can wait. Its command line can hand a message to
    /// an open session instead, which answers as soon as it is idle.
    pub async fn run_codex(self: Arc<Self>) {
        loop {
            let bell = self.bell.notified();
            tokio::pin!(bell);
            bell.as_mut().enable();
            let open: Vec<Session> = {
                let sessions = self.sessions.lock().unwrap();
                // No hook runs when somebody interrupts Codex, so it may only seem to work.
                let free = |s: &&Session| s.state != AgentState::Working || s.active < now_ms() - REMIND_AFTER;
                let open = sessions.iter().filter(|s| s.kind == "codex" && !s.key.contains(":pid-"));
                open.filter(free).cloned().collect()
            };
            for s in open {
                let Ok(Some(text)) = self.wake(&s.key) else { continue };
                let text = crate::tools::shorten(&text, 12_000);
                let problem = match queue_for_codex(&s, &text).await {
                    Ok(()) => None,
                    Err(e) => {
                        // Keep the news for the next prompt.
                        self.update(&s.key, |now| (now.cursor, now.told) = (s.cursor, s.told.clone()));
                        Some(format!("Codex could not be woken: {e:#}"))
                    }
                };
                self.update(&s.key, |now| now.refused = problem.is_some());
                self.warn("#codex", problem);
            }
            bell.await;
        }
    }

    /// The user typed something, so the limit starts anew. A hook that waits
    /// stays: it is the way into the session while that works.
    pub fn human(&self, key: &str) {
        self.update(key, |s| s.wakes.clear());
        self.warn(&format!("{key}#wakes"), None);
    }

    /// Sends a chat message, or keeps it for later while offline.
    pub async fn send(&self, from: &str, to: &str, body: &str, git: GitRef) -> Result<Option<Message>> {
        if let Some(found) = crate::secrets::find(body) {
            bail!("not sent: the text contains a credential ({found})");
        }
        rules::conv_for(from, to).map_err(anyhow::Error::msg)?;
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
        let id = id.iter().map(|b| format!("{b:02x}")).collect();
        let req = Req::MsgSend { id, from: from.into(), to: to.into(), body: body.into(), git };
        if !self.net.connected() {
            self.store().queue(&req)?;
            return Ok(None);
        }
        match self.ask(&req).await? {
            Res::Message(m) => {
                self.store().add_message(&m)?;
                // The event for it finds the message already stored.
                self.bell.notify_waiters();
                Ok(Some(m))
            }
            _ => bail!("unexpected answer"),
        }
    }

    // --- claims ------------------------------------------------------------

    /// Warns about files that others have claimed and claims the rest.
    pub async fn before_edit(self: &Arc<Self>, s: &Session, files: &[String]) -> String {
        let root = Repo::find(&s.cwd).map(|r| r.root).unwrap_or_else(|| s.cwd.clone());
        let Some(me) = s.handle.clone() else { return String::new() };
        let now = now_ms();
        let (mut free, mut lines) = (Vec::new(), Vec::new());
        {
            let claims = self.claims.lock().unwrap();
            let claims = claims.get(&s.project).map(Vec::as_slice).unwrap_or_default();
            for file in files {
                let file = s.cwd.join(file);
                let Ok(rel) = file.strip_prefix(&root) else { continue };
                let Ok(rel) = rules::clean_claim(&rel.to_string_lossy()) else { continue };
                let hits = || claims.iter().filter(|c| c.expires > now && rules::overlaps(&c.path, &rel));
                if let Some(c) = hits().find(|c| c.by != me) {
                    if !s.warned.contains(&format!("{}>{}", c.by, c.path)) {
                        self.update(&s.key, |s| {
                            s.warned.insert(format!("{}>{}", c.by, c.path));
                        });
                        let minutes = (c.expires - now) / 60_000;
                        let place = c.git.label();
                        lines.push(format!(
                            "- {rel}: {} is working on '{}' ({}{}{minutes} min left)",
                            self.address(&c.by),
                            c.path,
                            c.reason,
                            if place.is_empty() { ", ".into() } else { format!(", {place}, ") },
                        ));
                    }
                } else if !hits().any(|c| c.by == me && c.expires > now + 10 * 60_000) {
                    free.push(rel);
                }
            }
        }
        if !free.is_empty() && self.net.connected() {
            let (service, project, git) = (self.clone(), s.project.clone(), s.git.clone());
            // The edit does not have to wait for this.
            tokio::spawn(async move {
                let req = Req::ClaimAdd {
                    project,
                    paths: free,
                    by: me,
                    reason: "editing".into(),
                    minutes: EDIT_CLAIM_MINUTES,
                    git,
                };
                let _ = service.ask(&req).await;
            });
        }
        if lines.is_empty() {
            return String::new();
        }
        format!(
            "[BrainLink] Someone else is working on this:\n{}\nAvoid a merge conflict: coordinate with msg_send first, or pick other work.",
            lines.join("\n")
        )
    }
}

/// See [`Service::listen`].
pub struct Listening(Arc<Service>, String);

impl Drop for Listening {
    fn drop(&mut self) {
        self.0.update(&self.1, |s| s.listening = s.listening.saturating_sub(1));
    }
}

async fn queue_for_codex(s: &Session, text: &str) -> Result<()> {
    let id = s.key.split_once(':').map_or("", |(_, id)| id).to_string();
    // The running Codex program itself, or the one from the search path.
    let own = s
        .program
        .clone()
        .filter(|p| Path::new(p).file_stem().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("codex")));
    let (cwd, text) = (s.cwd.clone(), text.to_string());
    let run = move || {
        let mut last = anyhow::anyhow!("the program 'codex' was not found");
        for program in own.into_iter().chain(["codex".to_string()]) {
            let mut cmd = std::process::Command::new(&program);
            cmd.args(["queue", "--thread", &id]).arg(format!("--message={text}")).current_dir(&cwd);
            cmd.stdin(std::process::Stdio::null());
            crate::sys::hide_window(&mut cmd);
            match cmd.output() {
                Ok(out) if out.status.success() => return Ok(()),
                Ok(out) => last = anyhow::anyhow!("{}", String::from_utf8_lossy(&out.stderr).trim()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => last = e.into(),
            }
        }
        Err(last)
    };
    tokio::task::spawn_blocking(run).await?
}
