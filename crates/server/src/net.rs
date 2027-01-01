//! Connections, requests and live events.

use crate::db::{Audience, Db, Fail, Outcome, Session};
use crate::proposals::Decision;
use crate::{graph, load_key, new_invite};
use anyhow::{Context, Result};
use brainlink_proto::*;
use iroh::endpoint::{Connection, Endpoint, RecvStream, SendStream, presets};
use iroh::{RelayMode, RelayUrl};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{Semaphore, broadcast};

const MAX_CONNECTIONS: usize = 200;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

pub struct Server {
    pub data: PathBuf,
    pub started: std::time::Instant,
    db: Mutex<Db>,
    pub events: broadcast::Sender<(Audience, Event)>,
    /// Open event streams per device. A device is online while it has one.
    online: Mutex<HashMap<String, usize>>,
}

pub async fn serve(data: &Path) -> Result<()> {
    std::fs::create_dir_all(data)?;
    let key = load_key(data)?;
    let db = Db::open(&data.join("brainlink.db"))?;
    db.everybody_left()?;

    let port: u16 = env("BRAINLINK_PORT").map_or(Ok(4817), |p| p.parse()).context("BRAINLINK_PORT")?;
    let mut builder = Endpoint::builder(presets::N0)
        .secret_key(key)
        .alpns(vec![ALPN.to_vec()])
        .clear_ip_transports()
        .bind_addr(std::net::SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, port))?;
    // IPv6 is a bonus: many container networks do not have it.
    if std::net::UdpSocket::bind((std::net::Ipv6Addr::UNSPECIFIED, 0)).is_ok() {
        let v6 = std::net::SocketAddrV6::new(std::net::Ipv6Addr::UNSPECIFIED, port, 0, 0);
        builder = builder.bind_addr(v6)?;
    }
    for addr in env("BRAINLINK_ADVERTISE").iter().flat_map(|v| v.split(',')) {
        builder = builder.external_addr(addr.trim().parse().context("BRAINLINK_ADVERTISE")?);
    }
    let relay = env("BRAINLINK_RELAY");
    match relay.as_deref() {
        None => {}
        Some("off") => builder = builder.relay_mode(RelayMode::Disabled),
        Some(url) => builder = builder.relay_mode(RelayMode::custom([url.parse::<RelayUrl>()?])),
    }
    let endpoint = builder.bind().await?;
    let direct_only = relay.as_deref() == Some("off");
    if !direct_only && tokio::time::timeout(Duration::from_secs(10), endpoint.online()).await.is_err() {
        eprintln!("no relay reachable, only direct connections will work for now");
    }
    let server = Arc::new(Server {
        data: data.to_path_buf(),
        started: std::time::Instant::now(),
        db: Mutex::new(db),
        events: broadcast::channel(512).0,
        online: Mutex::default(),
    });
    server.sign_of_life(&endpoint)?;
    println!("BrainLink server {} is running on UDP port {port}", env!("CARGO_PKG_VERSION"));
    println!("server id: {}", endpoint.id());
    if !server.db().has_users()? {
        let (code, _) = new_invite(&server.db(), None, data, "owner", true, &[], 24)?;
        println!("\nNobody has joined yet. Create your own invitation with your name:");
        println!("  brainlink-server invite --owner YOUR-NAME");
        println!("or join as 'owner' with this code (works once, 24 hours):\n  {code}\n");
    }

    let web = env("BRAINLINK_WEB").unwrap_or_else(|| "0.0.0.0:4818".into());
    if web != "off" {
        // The page is a convenience. Agents must be able to work without it.
        match tokio::net::TcpListener::bind(&web).await {
            Ok(listener) => {
                println!("web page: http://{web} (password: brainlink-server password)");
                tokio::spawn(crate::web::serve(server.clone(), listener));
            }
            Err(e) => eprintln!("no web page, {web} cannot be used: {e}"),
        }
    }

    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    let stop = shutdown();
    tokio::pin!(stop);
    loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let server = server.clone();
                tokio::spawn(async move {
                    if let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(20), incoming).await {
                        server.connection(conn).await;
                    }
                    drop(slot);
                });
            }
            _ = tick.tick() => {
                server.sign_of_life(&endpoint)?;
                server.deal();
            }
            _ = &mut stop => break,
        }
    }
    println!("shutting down");
    endpoint.close().await;
    Ok(())
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

async fn shutdown() {
    #[cfg(unix)]
    {
        // Docker stops a container with SIGTERM.
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("signal handlers can be installed");
        tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

/// Ends the presence of a device when its event stream is dropped.
struct Presence<'a>(&'a Server, String);

impl Drop for Presence<'_> {
    fn drop(&mut self) {
        let mut online = self.0.online.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = online.get_mut(&self.1) {
            *n -= 1;
            if *n > 0 {
                return;
            }
        }
        online.remove(&self.1);
        drop(online);
        if let Ok(left) = self.0.db().device_left(&self.1) {
            for agent in left {
                self.0.publish(Audience::Project(agent.project.clone()), Event::Agent(agent));
            }
        }
    }
}

impl Server {
    /// Requests are short, so one lock around SQLite is enough.
    pub fn db(&self) -> MutexGuard<'_, Db> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn publish(&self, to: Audience, event: Event) {
        let _ = self.events.send((to, event));
    }

    fn publish_message(&self, message: Message) -> Outcome<()> {
        let to = match rules::parse_conv(&message.conv)? {
            rules::Conv::Group { project } => Audience::Project(project.into()),
            rules::Conv::Private(a, b) => Audience::Users(rules::user_of(a).into(), rules::user_of(b).into()),
        };
        self.publish(to, Event::Message(message));
        Ok(())
    }

    fn announce(&self, decision: Decision) -> Outcome<Res> {
        let Decision { proposal, task, news } = decision;
        let project = || Audience::Project(proposal.project.clone());
        // Programs from before proposals understand this one too.
        self.publish(project(), Event::ProjectsChanged);
        if let Some(task) = task {
            self.publish(project(), Event::Task(task));
        }
        for message in news {
            self.publish_message(message)?;
        }
        Ok(Res::Proposal(proposal))
    }

    fn deal(&self) {
        match self.db().deal(now_ms()) {
            Ok((tasks, news)) => {
                for task in tasks {
                    self.publish(Audience::Project(task.project.clone()), Event::Task(task));
                }
                for message in news {
                    if let Err(Fail(_, problem)) = self.publish_message(message) {
                        eprintln!("news of a task could not be sent: {problem}");
                    }
                }
            }
            Err(Fail(_, message)) => eprintln!("tasks could not be handed out: {message}"),
        }
    }

    fn sign_of_life(&self, endpoint: &Endpoint) -> Result<()> {
        let addr = serde_json::to_vec(&endpoint.addr())?;
        let path = self.data.join("address.json");
        if std::fs::read(&path).ok().as_deref() != Some(&addr) {
            std::fs::write(path, addr)?;
        }
        std::fs::write(self.data.join("alive"), b"")?;
        Ok(())
    }

    async fn connection(self: Arc<Self>, conn: Connection) {
        // The handshake proved that the peer owns this key.
        let device = conn.remote_id().to_string();
        conn.set_max_concurrent_bi_streams(32u32.into());
        conn.set_max_concurrent_uni_streams(0u32.into());
        let known = matches!(self.db().session(&device), Ok(Some(_)));
        if known {
            let _ = self.db().touch(&device);
        }
        let mut grace = (!known).then(|| tokio::time::Instant::now() + Duration::from_secs(30));
        loop {
            let next = async {
                match grace {
                    Some(at) => tokio::time::timeout_at(at, conn.accept_bi()).await.ok(),
                    None => Some(conn.accept_bi().await),
                }
            };
            let Some(Ok((send, recv))) = next.await else { break };
            if grace.is_some() && matches!(self.db().session(&device), Ok(Some(_))) {
                grace = None;
            }
            let (server, device) = (self.clone(), device.clone());
            tokio::spawn(async move {
                let _ = server.stream(device, send, recv).await;
            });
        }
        conn.close(0u32.into(), b"bye");
    }

    async fn stream(&self, device: String, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
        let session = self.db().session(&device).ok().flatten();
        // Strangers only get to send an invitation code.
        let limit = if session.is_some() { MAX_FRAME } else { 4096 };
        let bytes = tokio::time::timeout(REQUEST_TIMEOUT, recv.read_to_end(limit)).await??;
        let res = match (serde_json::from_slice::<Req>(&bytes), session) {
            (Err(e), _) => error(ErrorCode::Invalid, format!("request not understood: {e}")),
            (Ok(Req::Join { code, device: name }), _) => self.join(&device, &code, &name),
            (Ok(_), None) => error(ErrorCode::Denied, "this device has not joined"),
            (Ok(Req::Subscribe), Some(_)) => return self.subscribe(&device, send).await,
            (Ok(req), Some(session)) => {
                self.handle(&session, req).unwrap_or_else(|Fail(code, message)| Res::Error { code, message })
            }
        };
        send.write_all(&serde_json::to_vec(&res)?).await?;
        send.finish()?;
        // Keep the stream alive until the peer has everything.
        let _ = tokio::time::timeout(REQUEST_TIMEOUT, send.stopped()).await;
        Ok(())
    }

    fn join(&self, device: &str, code: &str, name: &str) -> Res {
        let Some((_, secret)) = ticket::decode(code) else {
            return error(ErrorCode::Invalid, "this is not an invitation code");
        };
        let mut db = self.db();
        let joined = db.join(device, name, &secret).and_then(|s| me(&db, &s));
        drop(db);
        match joined {
            Ok(me) => {
                println!("device '{}' joined for user '{}'", me.device, me.user);
                self.publish(Audience::Everybody, Event::ProjectsChanged);
                Res::Me(me)
            }
            Err(Fail(code, message)) => Res::Error { code, message },
        }
    }

    async fn subscribe(&self, device: &str, mut send: SendStream) -> Result<()> {
        let mut events = self.events.subscribe();
        *self.online.lock().unwrap_or_else(|e| e.into_inner()).entry(device.to_string()).or_default() += 1;
        let _presence = Presence(self, device.to_string());
        write_event(&mut send, &Event::Resync).await?;
        loop {
            let next = tokio::select! {
                next = events.recv() => next,
                // The peer closed the stream or the connection.
                _ = send.stopped() => return Ok(()),
            };
            let (to, event) = match next {
                Ok(next) => next,
                Err(broadcast::error::RecvError::Lagged(_)) => (Audience::Everybody, Event::Resync),
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            };
            // Looked up every time, so a revoked device is cut off at once.
            let visible = {
                let db = self.db();
                let Ok(Some(session)) = db.session(device) else { return Ok(()) };
                match &to {
                    Audience::Everybody => true,
                    Audience::Users(a, b) => session.user == *a || session.user == *b,
                    Audience::Project(p) => matches!(db.access(&session, p), Ok(Some(_))),
                }
            };
            if visible {
                write_event(&mut send, &event).await?;
            }
        }
    }

    pub fn handle(&self, s: &Session, req: Req) -> Result<Res, Fail> {
        let mut db = self.db();
        let project_event = |p: &str| Audience::Project(p.to_string());
        Ok(match req {
            Req::Join { .. } | Req::Subscribe => unreachable!("handled by the caller"),
            Req::Hello => Res::Me(me(&db, s)?),

            Req::ProjectList => Res::Projects { projects: db.projects(s)? },
            Req::ProjectCreate { id, name, keys } => {
                db.create_project(s, &id, &name, &keys)?;
                self.publish(Audience::Everybody, Event::ProjectsChanged);
                Res::Ok
            }
            Req::ProjectDelete { project } => {
                db.delete_project(s, &project)?;
                self.publish(Audience::Everybody, Event::ProjectsChanged);
                Res::Ok
            }
            Req::ProjectAddKeys { project, keys } => {
                db.add_keys(s, &project, &keys)?;
                self.publish(project_event(&project), Event::ProjectsChanged);
                Res::Ok
            }
            Req::ProjectDeal { project, on } => {
                db.set_deal(s, &project, on)?;
                self.publish(project_event(&project), Event::ProjectsChanged);
                Res::Ok
            }
            Req::MemberSet { project, user, access } => {
                db.set_member(s, &project, &user, access)?;
                self.publish(Audience::Everybody, Event::ProjectsChanged);
                Res::Ok
            }
            Req::InviteCreate { user, owner, projects, ttl_hours } => {
                let (code, expires) = new_invite(&db, Some(s), &self.data, &user, owner, &projects, ttl_hours)
                    .map_err(|e| Fail(ErrorCode::Denied, e.to_string()))?;
                Res::Invite { code, expires }
            }
            Req::DeviceList => {
                let mut devices = db.devices(s)?;
                let online = self.online.lock().unwrap_or_else(|e| e.into_inner());
                devices.iter_mut().for_each(|d| d.online = online.contains_key(&d.id));
                Res::Devices { devices }
            }
            Req::DeviceRevoke { id } => {
                db.revoke(s, &id)?;
                // Wakes the event stream of that device, which then ends.
                self.publish(Audience::Everybody, Event::ProjectsChanged);
                Res::Ok
            }

            Req::NoteList { project } => Res::Notes { notes: db.notes(s, &project)? },
            Req::NoteGet { project, path, rev } => Res::Note(db.note(s, &project, &path, rev)?),
            Req::NoteHistory { project, path } => Res::Notes { notes: db.history(s, &project, &path)? },
            Req::NotePut { project, path, base_rev, content, by, git } => {
                match db.put_note(s, &project, &path, base_rev, &content, &by, &git)? {
                    Ok(rev) => {
                        self.publish(
                            project_event(&project),
                            Event::NoteChanged { project, path, rev, deleted: false, by },
                        );
                        Res::Saved { rev }
                    }
                    Err(current) => Res::Stale { current },
                }
            }
            Req::NoteDelete { project, path, base_rev, by } => {
                match db.delete_note(s, &project, &path, base_rev, &by)? {
                    Ok(rev) => {
                        self.publish(
                            project_event(&project),
                            Event::NoteChanged { project, path, rev, deleted: true, by },
                        );
                        Res::Saved { rev }
                    }
                    Err(current) => Res::Stale { current },
                }
            }
            Req::Search { project, query, limit } => Res::Hits { hits: db.search(s, &project, &query, limit)? },

            Req::AgentRegister { key, kind, project, git, name, was } => {
                let agent = db.register(s, &key, &kind, &project, &git, name.as_deref(), was.as_deref())?;
                self.publish(project_event(&project), Event::Agent(agent.clone()));
                Res::Agent(agent)
            }
            Req::AgentState { handle, state, note, name, deaf } => {
                let agent = db.agent_state(s, &handle, state, note.as_deref(), name.as_deref(), deaf)?;
                self.publish(project_event(&agent.project), Event::Agent(agent.clone()));
                Res::Agent(agent)
            }
            Req::AgentList { project } => Res::Agents { agents: db.agents(s, project.as_deref())? },

            Req::MsgSend { id, from, to, body, git } => {
                let (message, fresh) = db.send(s, &id, &from, &to, &body, &git)?;
                if fresh {
                    self.publish_message(message.clone())?;
                }
                Res::Message(message)
            }
            Req::MsgSince { seq, limit } => Res::Messages { messages: db.messages_since(s, seq, limit)? },
            Req::MsgHistory { conv, before, limit } => {
                Res::Messages { messages: db.messages(s, &conv, before, limit)? }
            }
            Req::Chats => Res::Messages { messages: db.chats(s)? },

            Req::TaskList { project, include_done } => Res::Tasks { tasks: db.tasks(s, &project, include_done)? },
            Req::TaskAdd { project, title, body, by, assignee, git } => {
                let task = db.add_task(s, &project, &title, &body, &by, assignee.as_deref(), &git)?;
                self.publish(project_event(&project), Event::Task(task.clone()));
                Res::Task(task)
            }
            Req::TaskUpdate { id, state, assignee, note, by } => {
                let (task, news) = db.change_task(s, id, state, assignee.as_deref(), note.as_deref(), &by)?;
                self.publish(project_event(&task.project), Event::Task(task.clone()));
                for message in news {
                    self.publish_message(message)?;
                }
                Res::Task(task)
            }

            Req::ProposalList { project } => Res::Proposals { proposals: db.proposals(s, &project)? },
            Req::ProposalAdd { project, title, body, by } => {
                let proposal = db.add_proposal(s, &project, &title, &body, &by)?;
                self.publish(project_event(&project), Event::ProjectsChanged);
                Res::Proposal(proposal)
            }
            Req::ProposalVote { id, yes } => self.announce(db.vote(s, id, yes)?)?,
            Req::ProposalDecide { id, accept } => self.announce(db.decide(s, id, accept)?)?,

            Req::ClaimAdd { project, paths, by, reason, minutes, git } => {
                let (granted, claims) = db.claim(s, &project, &paths, &by, &reason, minutes, &git)?;
                if granted {
                    self.publish(project_event(&project), Event::ClaimsChanged { project });
                }
                Res::Claims { granted, claims }
            }
            Req::ClaimRelease { project, paths, by } => {
                db.release(s, &project, &paths, &by)?;
                self.publish(project_event(&project), Event::ClaimsChanged { project });
                Res::Ok
            }
            Req::ClaimList { project } => Res::Claims { granted: true, claims: db.claims(s, &project)? },

            Req::Pulse { zone } => {
                let (projects, moments) = db.beats(s, zone)?;
                let people = db.people(s)?;
                let online = self.online.lock().unwrap_or_else(|e| e.into_inner());
                let people = people.into_iter().map(|(person, devices)| Person {
                    online: devices.iter().any(|d| online.contains_key(d)),
                    ..person
                });
                Res::Pulse(Pulse { people: people.collect(), projects, moments })
            }
            Req::Graph { project } => {
                let notes = db.graph(s, project.as_deref())?;
                // Comparing the notes takes a moment, and needs no database.
                drop(db);
                Res::Graph(graph::build(notes))
            }
        })
    }
}

fn me(db: &Db, s: &Session) -> Result<Me, Fail> {
    Ok(Me {
        user: s.user.clone(),
        owner: s.owner,
        device: s.device_name.clone(),
        projects: db.projects(s)?,
        head: db.head()?,
    })
}

fn error(code: ErrorCode, message: impl Into<String>) -> Res {
    Res::Error { code, message: message.into() }
}

async fn write_event(send: &mut SendStream, event: &Event) -> Result<()> {
    let bytes = serde_json::to_vec(event)?;
    let mut frame = Vec::with_capacity(bytes.len() + 4);
    frame.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    frame.extend_from_slice(&bytes);
    send.write_all(&frame).await?;
    Ok(())
}
