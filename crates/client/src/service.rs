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

/// An agent may be woken this often before its user has to say something.
/// It stops two agents from thanking each other all night.
const MAX_WAKES: u32 = 12;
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

#[derive(Debug, Clone)]
pub struct Session {
    /// `kind:session-id`, stable when a session is resumed.
    pub key: String,
    pub kind: String,
    /// `None` until the server was reachable once.
    pub handle: Option<String>,
    pub project: String,
    pub cwd: PathBuf,
    pub ancestors: Vec<u32>,
    pub program: Option<String>,
    pub state: AgentState,
    pub note: String,
    pub git: GitRef,
    /// Last chat message this session has seen.
    pub cursor: i64,
    /// Times it was woken since its user last typed something.
    pub wakes: u32,
    /// Number of the newest waiting hook. Older ones give up.
    pub waiter: u64,
    pub warned: HashSet<String>,
    pub active: i64,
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
        let sessions = self.sessions.lock().unwrap();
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
            sessions: sessions
                .iter()
                .filter_map(|s| {
                    Some(Agent {
                        handle: s.handle.clone()?,
                        kind: s.kind.clone(),
                        project: s.project.clone(),
                        device: String::new(),
                        state: s.state,
                        note: s.note.clone(),
                        git: s.git.clone(),
                        seen: s.active,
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
                        self.spawn_full_sync(project);
                    }
                }
                Event::Agent(_) | Event::Task(_) => {}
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
        let keys: Vec<String> = self.sessions.lock().unwrap().iter().map(|s| s.key.clone()).collect();
        for key in keys {
            if let Err(e) = self.register(&key).await {
                self.warn("#agents", Some(format!("agent not registered: {e:#}")));
            }
        }
        for project in &me.projects {
            self.load_claims(&project.id).await?;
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
                    self.update(&s.key, |old| {
                        old.ancestors = s.ancestors.clone();
                        old.program = s.program.clone();
                    });
                }
                return Ok(Some(s));
            }
            self.close(&s.key).await;
        }
        let Some(project) = self.project_for(&cwd) else { return Ok(None) };
        // A tool call may have come before the first hook. The hook knows better.
        if let Some(pid) = caller.ancestors.first().filter(|_| caller.session.is_some()) {
            let prefix = format!("{}:pid-{pid}-", caller.kind);
            let old = self.sessions.lock().unwrap().iter().find(|s| s.key.starts_with(&prefix)).map(|s| s.key.clone());
            if let Some(key) = old {
                self.close(&key).await;
            }
        }
        let id = match &caller.session {
            Some(id) => id.clone(),
            // An agent without hooks: one session per agent process.
            None => format!("pid-{}-{}", caller.ancestors.first().unwrap_or(&0), now_ms() / 86_400_000),
        };
        let key = format!("{}:{id}", caller.kind);
        let known = self.store().session(&key)?.filter(|(_, p, _)| *p == project);
        let cursor = match &known {
            Some((.., cursor)) => *cursor,
            None => self.store().last_seq()?,
        };
        let session = Session {
            key: key.clone(),
            kind: caller.kind.clone(),
            handle: known.map(|k| k.0),
            project,
            git: Repo::find(&cwd).map(|r| r.position()).unwrap_or_default(),
            cwd,
            ancestors: caller.ancestors.clone(),
            program: caller.program.clone(),
            state: AgentState::Idle,
            note: String::new(),
            cursor,
            wakes: 0,
            waiter: 0,
            warned: HashSet::new(),
            active: now_ms(),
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

    async fn register(&self, key: &str) -> Result<()> {
        let Some(s) = self.sessions.lock().unwrap().iter().find(|s| s.key == key).cloned() else { return Ok(()) };
        let req = Req::AgentRegister { key: s.key, kind: s.kind, project: s.project.clone(), git: s.git };
        let Res::Agent(agent) = self.ask(&req).await? else { bail!("unexpected answer") };
        self.update(key, |s| s.handle = Some(agent.handle.clone()));
        self.store().set_session(key, &agent.handle, &s.project, s.cursor)?;
        if s.state != AgentState::Idle || !s.note.is_empty() {
            let note = Some(s.note).filter(|n| !n.is_empty());
            self.ask(&Req::AgentState { handle: agent.handle, state: s.state, note }).await?;
        }
        Ok(())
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
        if let Some(handle) = s.handle {
            let _ = self.store().set_session(key, &handle, &s.project, s.cursor);
            let release = Req::ClaimRelease { project: s.project, paths: vec![], by: handle.clone() };
            let _ = self.ask(&release).await;
            let _ = self.ask(&Req::AgentState { handle, state: AgentState::Gone, note: None }).await;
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
                let _ = me.ask(&Req::AgentState { handle, state, note }).await;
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

    fn wakes_now(&self, s: &Session) -> Result<bool> {
        let me = s.handle.as_deref().unwrap_or("");
        Ok(self.pending(s)?.iter().any(|m| rules::wakes(&m.conv, &m.from, &m.mentions, me)))
    }

    /// Messages that justify waking the session, if it still may be woken.
    pub fn wake(&self, key: &str) -> Result<Option<Vec<Message>>> {
        let Some(s) = self.sessions.lock().unwrap().iter().find(|s| s.key == key).cloned() else {
            return Ok(None);
        };
        if !self.wakes_now(&s)? {
            return Ok(None);
        }
        let name = s.handle.as_deref().unwrap_or("agent");
        if s.wakes >= MAX_WAKES {
            self.warn(
                &format!("{key}#wakes"),
                Some(format!("{name} got {MAX_WAKES} messages without you and now waits for your next prompt")),
            );
            return Ok(None);
        }
        self.update(key, |s| s.wakes += 1);
        self.take(key).map(Some)
    }

    /// Waits until the session should wake up. Only the newest waiter counts.
    pub async fn wait(&self, key: &str, limit: Duration) -> Result<Option<Vec<Message>>> {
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
            if let Some(list) = self.wake(key)? {
                return Ok(Some(list));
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
            let idle: Vec<Session> = {
                let sessions = self.sessions.lock().unwrap();
                let idle = sessions.iter().filter(|s| s.kind == "codex" && s.state != AgentState::Working);
                idle.filter(|s| !s.key.contains(":pid-")).cloned().collect()
            };
            for s in idle {
                let Ok(Some(list)) = self.wake(&s.key) else { continue };
                let text = crate::tools::shorten(&crate::tools::format_messages(&self, &list), 12_000);
                let problem = match queue_for_codex(&s, &text).await {
                    Ok(()) => None,
                    Err(e) => {
                        // Keep the messages for the next prompt.
                        self.update(&s.key, |now| now.cursor = s.cursor);
                        Some(format!("Codex could not be woken: {e:#}"))
                    }
                };
                self.warn("#codex", problem);
            }
            bell.await;
        }
    }

    /// The user typed something: waiting hooks end and the limit starts anew.
    pub fn human(&self, key: &str) {
        self.update(key, |s| {
            s.wakes = 0;
            s.waiter += 1;
        });
        self.warn(&format!("{key}#wakes"), None);
        self.bell.notify_waiters();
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
                            c.by,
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
