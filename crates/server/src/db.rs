//! All state of the server, in one SQLite file.
//!
//! Every function takes the signed-in user and checks what that user may do,
//! so the network code cannot forget a check.

use crate::{graph, meaning, search};
use brainlink_proto::{rules, *};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Serialize, de::DeserializeOwned};

/// Old versions kept per note.
const KEEP_VERSIONS: i64 = 50;
const MINUTE: i64 = 60_000;
/// Sessions that ended are still listed for this long, because their messages,
/// notes and tasks carry their name.
const REMEMBER_AGENTS: i64 = 90 * 24 * 60 * MINUTE;
/// Somebody may take a new task by hand before the server gives it away.
const FREE_FOR: i64 = 2 * MINUTE;
/// An agent that got a task has this long to start.
const START_WITHIN: i64 = 10 * MINUTE;
/// A session that ended may come back, for example after a restart of the PC.
const COMES_BACK: i64 = 15 * MINUTE;
const TRIES: i64 = 3;

#[derive(Debug)]
pub struct Fail(pub ErrorCode, pub String);
pub type Outcome<T> = Result<T, Fail>;

impl From<rusqlite::Error> for Fail {
    fn from(e: rusqlite::Error) -> Self {
        eprintln!("database error: {e}");
        Fail(ErrorCode::Internal, "database error, see the server log".into())
    }
}

/// Validation messages from `rules`.
impl From<&'static str> for Fail {
    fn from(e: &'static str) -> Self {
        Fail(ErrorCode::Invalid, e.into())
    }
}

pub(crate) fn fail<T>(code: ErrorCode, message: impl Into<String>) -> Outcome<T> {
    Err(Fail(code, message.into()))
}

/// Who gets to see an event.
#[derive(Debug, Clone)]
pub enum Audience {
    Project(String),
    Users(String, String),
    Everybody,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub device: String,
    pub device_name: String,
    pub user: String,
    pub owner: bool,
}

impl Session {
    /// The server itself, when it has to say something.
    pub(crate) fn server() -> Self {
        Self { device: String::new(), device_name: String::new(), user: rules::SERVER.into(), owner: true }
    }
}

pub struct Db {
    pub(crate) conn: Connection,
}

pub(crate) fn word<T: Serialize>(value: T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        _ => unreachable!("only used with plain enums"),
    }
}

pub(crate) fn from_word<T: DeserializeOwned>(text: String) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(text)).map_err(bad_column)
}

pub(crate) fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("plain data always encodes")
}

fn from_json<T: DeserializeOwned>(text: String) -> rusqlite::Result<T> {
    serde_json::from_str(&text).map_err(bad_column)
}

fn bad_column(e: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
}

pub(crate) fn limited(text: &str, max: usize, what: &str) -> Outcome<()> {
    if text.len() > max {
        return fail(ErrorCode::Invalid, format!("{what} is too long (limit {max} bytes)"));
    }
    Ok(())
}

impl Db {
    pub fn open(path: &std::path::Path) -> rusqlite::Result<Self> {
        Self::setup(Connection::open(path)?)
    }

    #[cfg(test)]
    pub fn memory() -> Self {
        Self::setup(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn setup(conn: Connection) -> rusqlite::Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA cache_size=-4000;",
        )?;
        conn.execute_batch(include_str!("schema.sql"))?;
        // Columns that came later, for a database from an older version.
        for (table, column, kind) in [
            ("projects", "deal", "INTEGER NOT NULL DEFAULT 1"),
            ("agents", "name", "TEXT NOT NULL DEFAULT ''"),
            ("agents", "address", "TEXT NOT NULL DEFAULT ''"),
            ("agents", "deaf", "INTEGER NOT NULL DEFAULT 0"),
            ("tasks", "dealt", "INTEGER NOT NULL DEFAULT 0"),
            ("tasks", "tries", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            let known = "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)";
            if !conn.query_row(known, [table, column], |r| r.get::<_, bool>(0))? {
                conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))?;
            }
        }
        search::fill_vectors(&conn)?;
        Ok(Self { conn })
    }

    pub fn has_users(&self) -> rusqlite::Result<bool> {
        self.conn.query_row("SELECT EXISTS(SELECT 1 FROM users)", [], |r| r.get(0))
    }

    // --- sign-in -----------------------------------------------------------

    pub fn session(&self, device: &str) -> Outcome<Option<Session>> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT d.name, u.name, u.owner FROM devices d JOIN users u ON u.name = d.user
                 WHERE d.id = ?1 AND d.revoked = 0",
            )?
            .query_row([device], |r| {
                Ok(Session { device: device.into(), device_name: r.get(0)?, user: r.get(1)?, owner: r.get(2)? })
            })
            .optional()?)
    }

    pub fn touch(&self, device: &str) -> Outcome<()> {
        self.conn.execute("UPDATE devices SET last_seen = ?2 WHERE id = ?1", params![device, now_ms()])?;
        Ok(())
    }

    /// Stores an invitation. `by` is `None` for the command line on the server.
    pub fn invite(
        &self,
        by: Option<&Session>,
        secret: &[u8; 16],
        user: &str,
        owner: bool,
        projects: &[(String, Access)],
        ttl_hours: u32,
    ) -> Outcome<i64> {
        rules::check_id(user)?;
        if user == "all" || user == rules::SERVER {
            return fail(ErrorCode::Invalid, format!("'{user}' is reserved"));
        }
        if let Some(s) = by {
            let known: bool =
                self.conn.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE name = ?1)", [user], |r| r.get(0))?;
            // An invitation for an existing name adds a device to that person,
            // so only that person or the owner may create it.
            if !s.owner && (owner || (known && user != s.user)) {
                return fail(ErrorCode::Denied, "only the owner may do this");
            }
            for (project, _) in projects {
                self.need(s, project, Access::Admin)?;
            }
        }
        let expires = now_ms() + i64::from(ttl_hours.clamp(1, 24 * 14)) * 3_600_000;
        self.conn.execute("DELETE FROM invites WHERE expires < ?1", [now_ms()])?;
        self.conn.execute(
            "INSERT INTO invites(hash, user, owner, projects, expires) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![secret_hash(secret), user, owner, json(&projects), expires],
        )?;
        Ok(expires)
    }

    /// Redeems an invitation. It works once.
    pub fn join(&mut self, device: &str, device_name: &str, secret: &[u8; 16]) -> Outcome<Session> {
        let device_name: String = device_name.chars().filter(|c| !c.is_control()).take(60).collect();
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let found = tx
            .query_row(
                "DELETE FROM invites WHERE hash = ?1 AND expires >= ?2 RETURNING user, owner, projects",
                params![secret_hash(secret), now_ms()],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?;
        let Some((user, owner, projects)) = found else {
            return fail(ErrorCode::Denied, "invitation is unknown, used or expired");
        };
        tx.execute(
            "INSERT INTO users(name, owner, created) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET owner = max(owner, excluded.owner)",
            params![user, owner, now_ms()],
        )?;
        tx.execute(
            "INSERT INTO devices(id, user, name, last_seen) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET user = excluded.user, name = excluded.name, revoked = 0",
            params![device, user, device_name, now_ms()],
        )?;
        for (project, access) in from_json::<Vec<(String, Access)>>(projects)? {
            tx.execute(
                // The project may be gone since the invitation was written.
                "INSERT INTO members(project, user, access) SELECT id, ?2, ?3 FROM projects WHERE id = ?1
                 ON CONFLICT(project, user) DO UPDATE SET access = excluded.access",
                params![project, user, word(access)],
            )?;
        }
        tx.commit()?;
        self.session(device)?.ok_or_else(|| Fail(ErrorCode::Internal, "device was not stored".into()))
    }

    pub fn devices(&self, s: &Session) -> Outcome<Vec<Device>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, user, name, last_seen FROM devices WHERE revoked = 0 AND (?1 OR user = ?2) ORDER BY user, name",
        )?;
        let rows = stmt.query_map(params![s.owner, s.user], |r| {
            Ok(Device { id: r.get(0)?, user: r.get(1)?, name: r.get(2)?, last_seen: r.get(3)?, online: false })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn revoke(&self, s: &Session, id: &str) -> Outcome<()> {
        let n = self.conn.execute(
            "UPDATE devices SET revoked = 1 WHERE id = ?1 AND (?2 OR user = ?3)",
            params![id, s.owner, s.user],
        )?;
        if n == 0 { fail(ErrorCode::NotFound, "no such device") } else { Ok(()) }
    }

    // --- projects ----------------------------------------------------------

    pub fn access(&self, s: &Session, project: &str) -> Outcome<Option<Access>> {
        if s.owner {
            let known: bool =
                self.conn.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1)", [project], |r| r.get(0))?;
            return Ok(known.then_some(Access::Admin));
        }
        Ok(self
            .conn
            .prepare_cached("SELECT access FROM members WHERE project = ?1 AND user = ?2")?
            .query_row([project, &s.user], |r| from_word(r.get(0)?))
            .optional()?)
    }

    pub(crate) fn need(&self, s: &Session, project: &str, wanted: Access) -> Outcome<()> {
        match self.access(s, project)? {
            Some(a) if a >= wanted => Ok(()),
            Some(_) => fail(ErrorCode::Denied, format!("no {} access to project '{project}'", word(wanted))),
            // Same answer for unknown and hidden projects.
            None => fail(ErrorCode::NotFound, format!("no project '{project}'")),
        }
    }

    /// `name` must be the user or one of the user's agents.
    pub(crate) fn own(&self, s: &Session, name: &str) -> Outcome<()> {
        rules::check_party(name)?;
        if rules::user_of(name) != s.user {
            return fail(ErrorCode::Denied, format!("'{name}' does not belong to you"));
        }
        Ok(())
    }

    pub fn projects(&self, s: &Session) -> Outcome<Vec<Project>> {
        let mut stmt = self.conn.prepare_cached("SELECT id, name, deal FROM projects ORDER BY id")?;
        let all: Vec<(String, String, bool)> =
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for (id, name, deal) in all {
            let Some(access) = self.access(s, &id)? else { continue };
            let keys = self
                .conn
                .prepare_cached("SELECT key FROM project_keys WHERE project = ?1 ORDER BY key")?
                .query_map([&id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let members = self
                .conn
                .prepare_cached("SELECT user, access FROM members WHERE project = ?1 ORDER BY user")?
                .query_map([&id], |r| Ok((r.get(0)?, from_word(r.get(1)?)?)))?
                .collect::<Result<_, _>>()?;
            out.push(Project { id, name, access, keys, members, deal: Some(deal) });
        }
        Ok(out)
    }

    pub fn create_project(&mut self, s: &Session, id: &str, name: &str, keys: &[String]) -> Outcome<()> {
        rules::check_id(id)?;
        limited(name, 200, "name")?;
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "INSERT INTO projects(id, name, created) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            params![id, name, now_ms()],
        )?;
        if n == 0 {
            return fail(ErrorCode::Conflict, format!("project '{id}' already exists"));
        }
        // Nobody in particular created it if it comes from the web page.
        if !s.user.is_empty() {
            tx.execute("INSERT INTO members(project, user, access) VALUES (?1, ?2, 'admin')", [id, &s.user])?;
        }
        tx.commit()?;
        self.add_keys(s, id, keys)
    }

    pub fn delete_project(&mut self, s: &Session, project: &str) -> Outcome<()> {
        self.need(s, project, Access::Admin)?;
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM votes WHERE proposal IN (SELECT id FROM proposals WHERE project = ?1)", [project])?;
        for table in
            ["proposals", "claims", "tasks", "agents", "chunks", "versions", "notes", "members", "project_keys"]
        {
            tx.execute(&format!("DELETE FROM {table} WHERE project = ?1"), [project])?;
        }
        let topics = format!("#{project}/");
        tx.execute(
            "DELETE FROM messages WHERE conv = '#' || ?1 OR substr(conv, 1, length(?2)) = ?2",
            [project, &topics],
        )?;
        tx.execute("DELETE FROM former_names WHERE handle NOT IN (SELECT handle FROM agents)", [])?;
        tx.execute("DELETE FROM projects WHERE id = ?1", [project])?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_deal(&self, s: &Session, project: &str, on: bool) -> Outcome<()> {
        self.need(s, project, Access::Write)?;
        self.conn.execute("UPDATE projects SET deal = ?2 WHERE id = ?1", params![project, on])?;
        Ok(())
    }

    pub fn add_keys(&self, s: &Session, project: &str, keys: &[String]) -> Outcome<()> {
        self.need(s, project, Access::Write)?;
        for key in keys.iter().take(20) {
            limited(key, 300, "key")?;
            if !(key.starts_with("remote:") || key.starts_with("root:")) {
                return fail(ErrorCode::Invalid, "unknown kind of project key");
            }
            self.conn.execute("INSERT OR IGNORE INTO project_keys(project, key) VALUES (?1, ?2)", [project, key])?;
        }
        Ok(())
    }

    pub fn set_member(&self, s: &Session, project: &str, user: &str, access: Option<Access>) -> Outcome<()> {
        self.need(s, project, Access::Admin)?;
        match access {
            Some(access) => {
                let known: bool =
                    self.conn.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE name = ?1)", [user], |r| r.get(0))?;
                if !known {
                    return fail(ErrorCode::NotFound, format!("no user '{user}', send an invitation instead"));
                }
                self.conn.execute(
                    "INSERT INTO members(project, user, access) VALUES (?1, ?2, ?3)
                     ON CONFLICT(project, user) DO UPDATE SET access = excluded.access",
                    params![project, user, word(access)],
                )?
            }
            None => self.conn.execute("DELETE FROM members WHERE project = ?1 AND user = ?2", [project, user])?,
        };
        Ok(())
    }

    // --- overview ----------------------------------------------------------

    /// Everybody the user may know about, with their devices.
    pub fn people(&self, s: &Session) -> Outcome<Vec<(Person, Vec<String>)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT name, owner FROM users WHERE ?1 OR name = ?2 OR name IN (
               SELECT user FROM members WHERE project IN (SELECT project FROM members WHERE user = ?2))
             ORDER BY name",
        )?;
        let mut devices =
            self.conn.prepare_cached("SELECT id, last_seen FROM devices WHERE revoked = 0 AND user = ?1")?;
        let mut out = Vec::new();
        for row in stmt.query_map(params![s.owner, s.user], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (name, owner): (String, bool) = row?;
            let list: Vec<(String, i64)> =
                devices.query_map([&name], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            let seen = list.iter().map(|d| d.1).max().unwrap_or(0);
            out.push((Person { name, owner, online: false, seen }, list.into_iter().map(|d| d.0).collect()));
        }
        Ok(out)
    }

    pub fn beats(&self, s: &Session, zone: i32) -> Outcome<(Vec<Beat>, Vec<Moment>)> {
        const DAY: i64 = 24 * 3_600_000;
        const MOMENTS: usize = 40;
        let zone = zone.clamp(-14 * 60, 14 * 60) as i64 * 60_000;
        let first = (now_ms() + zone) / DAY - (PULSE_DAYS as i64 - 1);
        let (mut beats, mut moments) = (Vec::new(), Vec::new());
        for Project { id, .. } in self.projects(s)? {
            let count = |sql: &str| self.conn.prepare_cached(sql)?.query_row([&id], |r| r.get::<_, u32>(0));
            let mut beat = Beat {
                notes: count("SELECT count(*) FROM notes WHERE project = ?1 AND deleted = 0")?,
                messages: count("SELECT count(*) FROM messages WHERE conv = '#' || ?1 OR conv GLOB '#' || ?1 || '/*'")?,
                tasks: [0; 4],
                days: vec![0; PULSE_DAYS],
                last: 0,
                project: id.clone(),
            };
            let mut stmt =
                self.conn.prepare_cached("SELECT state, count(*) FROM tasks WHERE project = ?1 GROUP BY state")?;
            for row in stmt.query_map([&id], |r| Ok((from_word::<TaskState>(r.get(0)?)?, r.get(1)?)))? {
                let (state, n): (TaskState, u32) = row?;
                beat.tasks[state as usize] = n;
            }
            let mut stmt = self.conn.prepare_cached(
                "SELECT (at + ?3) / ?4, max(at), count(*) FROM (
                   SELECT at FROM versions WHERE project = ?1 AND at >= ?2 UNION ALL
                   SELECT at FROM messages WHERE at >= ?2 AND (conv = '#' || ?1 OR conv GLOB '#' || ?1 || '/*'))
                 GROUP BY 1",
            )?;
            for row in
                stmt.query_map(params![id, first * DAY - zone, zone, DAY], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            {
                let (day, last, n): (i64, i64, u32) = row?;
                beat.last = beat.last.max(last);
                if let Some(slot) = beat.days.get_mut((day - first).max(0) as usize) {
                    *slot = n;
                }
            }
            let mut stmt = self.conn.prepare_cached(
                "SELECT v.at, v.by, n.path, v.rev = 1, v.deleted FROM versions v
                 JOIN notes n ON n.project = v.project AND n.key = v.key
                 WHERE v.project = ?1 ORDER BY v.at DESC LIMIT ?2",
            )?;
            for row in stmt.query_map(params![id, MOMENTS as i64], |r| {
                let what = What::Note { path: r.get(2)?, new: r.get(3)?, deleted: r.get(4)? };
                Ok(Moment { project: id.clone(), at: r.get(0)?, by: r.get(1)?, what })
            })? {
                moments.push(row?);
            }
            let mut stmt = self.conn.prepare_cached(
                "SELECT updated, coalesce(assignee, by), id, title, state FROM tasks
                 WHERE project = ?1 ORDER BY updated DESC LIMIT ?2",
            )?;
            for row in stmt.query_map(params![id, MOMENTS as i64], |r| {
                let what = What::Task { id: r.get(2)?, title: r.get(3)?, state: from_word(r.get(4)?)? };
                Ok(Moment { project: id.clone(), at: r.get(0)?, by: r.get(1)?, what })
            })? {
                let moment = row?;
                beat.last = beat.last.max(moment.at);
                moments.push(moment);
            }
            beats.push(beat);
        }
        moments.sort_by_key(|m| std::cmp::Reverse(m.at));
        moments.truncate(MOMENTS);
        Ok((beats, moments))
    }

    /// The notes of one or all projects, ready for [`graph::build`].
    pub fn graph(&self, s: &Session, project: Option<&str>) -> Outcome<Vec<graph::Source>> {
        let projects = match project {
            Some(id) => {
                self.need(s, id, Access::Read)?;
                vec![id.to_string()]
            }
            None => self.projects(s)?.into_iter().map(|p| p.id).collect(),
        };
        let mut out = Vec::new();
        for project in projects {
            let mut vectors = std::collections::HashMap::<String, [f32; meaning::DIMS]>::new();
            let mut stmt = self.conn.prepare_cached("SELECT key, vector FROM chunks WHERE project = ?1")?;
            let mut rows = stmt.query([&project])?;
            while let Some(row) = rows.next()? {
                let sum = vectors.entry(row.get(0)?).or_insert([0.0; meaning::DIMS]);
                if let rusqlite::types::ValueRef::Blob(vector) = row.get_ref(1)? {
                    sum.iter_mut().zip(vector).for_each(|(s, &v)| *s += v as i8 as f32);
                }
            }
            let mut stmt = self.conn.prepare_cached(
                "SELECT n.key, n.path, n.updated, n.by, v.content,
                   (SELECT min(o.at) FROM versions o WHERE o.project = n.project AND o.key = n.key)
                 FROM notes n JOIN versions v ON v.project = n.project AND v.key = n.key AND v.rev = n.rev
                 WHERE n.project = ?1 AND n.deleted = 0 ORDER BY n.key",
            )?;
            for row in stmt.query_map([&project], |r| {
                let (key, path, content): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(4)?);
                let node = GraphNode {
                    title: graph::title(&path, &content),
                    words: content.split_whitespace().count() as u32,
                    created: r.get(5)?,
                    updated: r.get(2)?,
                    by: r.get(3)?,
                    project: project.clone(),
                    path,
                };
                Ok(graph::Source { node, content, vector: vectors.remove(&key).unwrap_or([0.0; meaning::DIMS]) })
            })? {
                out.push(row?);
            }
        }
        Ok(out)
    }

    // --- notes -------------------------------------------------------------

    fn meta(r: &Row) -> rusqlite::Result<NoteMeta> {
        Ok(NoteMeta {
            path: r.get(0)?,
            rev: r.get(1)?,
            hash: r.get(2)?,
            deleted: r.get(3)?,
            updated: r.get(4)?,
            by: r.get(5)?,
        })
    }

    pub fn notes(&self, s: &Session, project: &str) -> Outcome<Vec<NoteMeta>> {
        self.need(s, project, Access::Read)?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT path, rev, hash, deleted, updated, by FROM notes WHERE project = ?1 ORDER BY key",
        )?;
        Ok(stmt.query_map([project], Self::meta)?.collect::<Result<_, _>>()?)
    }

    pub fn note(&self, s: &Session, project: &str, path: &str, rev: Option<i64>) -> Outcome<Note> {
        self.need(s, project, Access::Read)?;
        let key = path.to_lowercase();
        let mut meta = self
            .conn
            .prepare_cached("SELECT path, rev, hash, deleted, updated, by FROM notes WHERE project = ?1 AND key = ?2")?
            .query_row([project, &key], Self::meta)
            .optional()?
            .ok_or_else(|| Fail(ErrorCode::NotFound, format!("no note '{path}'")))?;
        let wanted = rev.unwrap_or(meta.rev);
        let (content, deleted, at, by, git) = self
            .conn
            .prepare_cached(
                "SELECT content, deleted, at, by, git FROM versions WHERE project = ?1 AND key = ?2 AND rev = ?3",
            )?
            .query_row(params![project, key, wanted], |r| {
                Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, from_json(r.get(4)?)?))
            })
            .optional()?
            .ok_or_else(|| Fail(ErrorCode::NotFound, format!("'{path}' has no revision {wanted}")))?;
        meta = NoteMeta { rev: wanted, hash: hash(&content), deleted, updated: at, by, ..meta };
        Ok(Note { meta, content, git })
    }

    pub fn history(&self, s: &Session, project: &str, path: &str) -> Outcome<Vec<NoteMeta>> {
        self.need(s, project, Access::Read)?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT ?3, rev, '', deleted, at, by FROM versions WHERE project = ?1 AND key = ?2 ORDER BY rev DESC",
        )?;
        Ok(stmt.query_map([project, &path.to_lowercase(), path], Self::meta)?.collect::<Result<_, _>>()?)
    }

    /// Saves a note if it is based on the current revision.
    pub fn put_note(
        &mut self,
        s: &Session,
        project: &str,
        path: &str,
        base_rev: i64,
        content: &str,
        by: &str,
        git: &GitRef,
    ) -> Outcome<Result<i64, Note>> {
        self.need(s, project, Access::Write)?;
        self.own(s, by)?;
        rules::check_path(path)?;
        limited(content, MAX_NOTE, "note")?;
        let content = normalize(content);
        let digest = hash(&content);
        let key = path.to_lowercase();
        let current = match self.note(s, project, path, None) {
            Ok(n) => Some(n),
            Err(Fail(ErrorCode::NotFound, _)) => None,
            Err(e) => return Err(e),
        };
        let mut rev = 1;
        if let Some(cur) = current {
            if !cur.meta.deleted {
                if cur.meta.path != path {
                    return fail(ErrorCode::Conflict, format!("'{}' already exists", cur.meta.path));
                }
                if cur.meta.hash == digest {
                    return Ok(Ok(cur.meta.rev));
                }
                if cur.meta.rev != base_rev {
                    return Ok(Err(cur));
                }
            }
            // Writing to a deleted note brings it back: an edit beats a delete.
            rev = cur.meta.rev + 1;
        }
        self.store(project, &key, path, rev, &digest, false, &content, by, git)?;
        Ok(Ok(rev))
    }

    pub fn delete_note(
        &mut self,
        s: &Session,
        project: &str,
        path: &str,
        base_rev: i64,
        by: &str,
    ) -> Outcome<Result<i64, Note>> {
        self.need(s, project, Access::Write)?;
        self.own(s, by)?;
        let cur = self.note(s, project, path, None)?;
        if cur.meta.deleted {
            return Ok(Ok(cur.meta.rev));
        }
        if cur.meta.rev != base_rev {
            return Ok(Err(cur));
        }
        let (key, rev) = (path.to_lowercase(), base_rev + 1);
        self.store(project, &key, &cur.meta.path, rev, "", true, "", by, &GitRef::default())?;
        Ok(Ok(rev))
    }

    #[allow(clippy::too_many_arguments)]
    fn store(
        &mut self,
        project: &str,
        key: &str,
        path: &str,
        rev: i64,
        digest: &str,
        deleted: bool,
        content: &str,
        by: &str,
        git: &GitRef,
    ) -> Outcome<()> {
        let at = now_ms();
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO notes(project, key, path, rev, hash, deleted, updated, by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(project, key) DO UPDATE SET path = excluded.path, rev = excluded.rev,
               hash = excluded.hash, deleted = excluded.deleted, updated = excluded.updated, by = excluded.by",
            params![project, key, path, rev, digest, deleted, at, by],
        )?;
        tx.execute(
            "INSERT INTO versions(project, key, rev, deleted, content, at, by, git)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![project, key, rev, deleted, content, at, by, json(git)],
        )?;
        tx.execute(
            "DELETE FROM versions WHERE project = ?1 AND key = ?2 AND rev <= ?3",
            params![project, key, rev - KEEP_VERSIONS],
        )?;
        tx.execute("DELETE FROM chunks WHERE project = ?1 AND key = ?2", [project, key])?;
        if !deleted {
            let mut insert = tx.prepare_cached(
                "INSERT INTO chunks(project, key, vector, heading, body) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for chunk in search::chunks(path, content) {
                let vector = search::vector(key, &chunk);
                let vector = vector.as_ref().map_or(&[][..], |v| v);
                insert.execute(params![project, key, vector, chunk.heading, chunk.body])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn search(&self, s: &Session, project: &str, query: &str, limit: u32) -> Outcome<Vec<Hit>> {
        self.need(s, project, Access::Read)?;
        limited(query, 1000, "query")?;
        Ok(search::run(&self.conn, project, query, limit.clamp(1, 50) as usize)?)
    }

    // --- agents ------------------------------------------------------------

    const AGENT: &str = "SELECT a.handle, a.kind, a.project, d.name, a.state, a.note, a.git, a.seen,
                           a.name, a.address, a.deaf FROM agents a JOIN devices d ON d.id = a.device";

    fn agent_row(r: &Row) -> rusqlite::Result<Agent> {
        Ok(Agent {
            handle: r.get(0)?,
            kind: r.get(1)?,
            project: r.get(2)?,
            device: r.get(3)?,
            state: from_word(r.get(4)?)?,
            note: r.get(5)?,
            git: from_json(r.get(6)?)?,
            seen: r.get(7)?,
            name: r.get(8)?,
            address: r.get(9)?,
            deaf: r.get(10)?,
        })
    }

    fn agent(&self, handle: &str) -> Outcome<Agent> {
        self.conn
            .prepare_cached(&format!("{} WHERE a.handle = ?1", Self::AGENT))?
            .query_row([handle], Self::agent_row)
            .optional()?
            .ok_or_else(|| Fail(ErrorCode::NotFound, format!("no agent '{handle}'")))
    }

    /// Gives a session its handle. The same session always gets the same one,
    /// and no other session ever gets it: old messages must not change hands.
    #[allow(clippy::too_many_arguments)]
    pub fn register(
        &mut self,
        s: &Session,
        key: &str,
        kind: &str,
        project: &str,
        git: &GitRef,
        name: Option<&str>,
        was: Option<&str>,
    ) -> Outcome<Agent> {
        self.need(s, project, Access::Read)?;
        rules::check_id(kind)?;
        if kind.len() > 20 {
            return fail(ErrorCode::Invalid, "agent kind is too long");
        }
        limited(key, 200, "session key")?;
        if let Some(was) = was {
            self.conn.execute(
                "UPDATE agents SET key = ?2 WHERE device = ?1 AND key = ?3
                   AND NOT EXISTS(SELECT 1 FROM agents WHERE device = ?1 AND key = ?2)",
                [&s.device, key, was],
            )?;
        }
        let known: Option<String> = self
            .conn
            .query_row("SELECT handle FROM agents WHERE device = ?1 AND key = ?2", [&s.device, key], |r| r.get(0))
            .optional()?;
        let handle = match known {
            Some(h) => h,
            None => {
                let start = format!("{}/{kind}-", s.user);
                let last: i64 = self.conn.query_row(
                    "SELECT coalesce(max(CAST(substr(handle, length(?1) + 1) AS INTEGER)), 0) FROM agents
                     WHERE substr(handle, 1, length(?1)) = ?1",
                    [&start],
                    |r| r.get(0),
                )?;
                format!("{start}{}", last + 1)
            }
        };
        self.conn.execute(
            "INSERT INTO agents(handle, device, key, kind, project, state, note, git, seen)
             VALUES (?1, ?2, ?3, ?4, ?5, 'idle', '', ?6, ?7)
             ON CONFLICT(handle) DO UPDATE SET device = excluded.device, key = excluded.key, kind = excluded.kind,
               project = excluded.project, state = excluded.state, git = excluded.git, seen = excluded.seen",
            params![handle, s.device, key, kind, project, json(git), now_ms()],
        )?;
        self.name_agent(&handle, name)?;
        self.agent(&handle)
    }

    pub fn agent_state(
        &self,
        s: &Session,
        handle: &str,
        state: AgentState,
        note: Option<&str>,
        name: Option<&str>,
        deaf: Option<bool>,
    ) -> Outcome<Agent> {
        if let Some(note) = note {
            limited(note, 300, "status")?;
        }
        let n = self.conn.execute(
            "UPDATE agents SET state = ?3, note = coalesce(?4, note), deaf = coalesce(?5, deaf), seen = ?6
             WHERE handle = ?1 AND device = ?2",
            params![handle, s.device, word(state), note, deaf, now_ms()],
        )?;
        if n == 0 {
            return fail(ErrorCode::NotFound, format!("no agent '{handle}' on this device"));
        }
        if name.is_some() {
            self.name_agent(handle, name)?;
        }
        self.agent(handle)
    }

    /// Sets the name, or checks the old one again: the address of a session
    /// that comes back may belong to another one by now.
    fn name_agent(&self, handle: &str, name: Option<&str>) -> Outcome<()> {
        let old = self.agent(handle)?;
        let name = match name {
            Some(name) => rules::title(name),
            None => old.name.clone(),
        };
        let taken = |address: &str| {
            self.conn
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM agents WHERE handle != ?1
                       AND (handle = ?2 OR (address = ?2 AND state != 'gone')))",
                )?
                .query_row([handle, address], |r| r.get::<_, bool>(0))
        };
        let user = rules::user_of(handle);
        let mut address = String::new();
        if let Some(slug) = rules::slug(&name) {
            let short = slug[..slug.len().min(36)].trim_end_matches('-');
            for n in 1..100 {
                address = if n == 1 { format!("{user}/{slug}") } else { format!("{user}/{short}-{n}") };
                if !taken(&address)? {
                    break;
                }
            }
        }
        if (&name, &address) != (&old.name, &old.address) {
            if !old.address.is_empty() {
                self.conn.execute("INSERT OR REPLACE INTO former_names VALUES (?1, ?2)", [&old.address, handle])?;
            }
            self.conn
                .execute("UPDATE agents SET name = ?2, address = ?3 WHERE handle = ?1", [handle, &name, &address])?;
        }
        Ok(())
    }

    /// Finds the agent somebody means: by its handle, by its name, or loosely
    /// as in `anna/claude` or `anna/login`. Anything else stays as it is.
    fn resolve(&self, s: &Session, party: &str) -> Outcome<String> {
        let party = party.trim_start_matches('@');
        rules::check_party(party)?;
        let Some((user, agent)) = party.split_once('/') else { return Ok(party.into()) };
        let exact = self
            .conn
            .prepare_cached(
                "SELECT handle FROM agents
                 WHERE handle = ?1 OR address = ?1 OR handle = (SELECT handle FROM former_names WHERE address = ?1)
                 ORDER BY handle = ?1 DESC, address = ?1 DESC, state != 'gone' DESC, seen DESC LIMIT 1",
            )?
            .query_row([party], |r| r.get(0))
            .optional()?;
        if let Some(handle) = exact {
            return Ok(handle);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT handle, project FROM agents WHERE state != 'gone' AND substr(handle, 1, length(?1)) = ?1
               AND (kind = ?2 OR substr(address, 1, length(?3)) = ?3) ORDER BY deaf, seen DESC",
        )?;
        for row in stmt.query_map([&format!("{user}/"), agent, party], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (handle, project): (String, String) = row?;
            if self.access(s, &project)?.is_some() {
                return Ok(handle);
            }
        }
        Ok(party.into())
    }

    /// What people and agents call `party`.
    fn address(&self, party: &str) -> Outcome<String> {
        let found: Option<String> = self
            .conn
            .prepare_cached("SELECT address FROM agents WHERE handle = ?1 AND address != ''")?
            .query_row([party], |r| r.get(0))
            .optional()?;
        Ok(found.unwrap_or_else(|| party.into()))
    }

    /// Marks the agents of a device as gone and returns those that changed.
    pub fn device_left(&self, device: &str) -> Outcome<Vec<Agent>> {
        let handles: Vec<String> = self
            .conn
            .prepare_cached(
                "UPDATE agents SET state = 'gone', seen = ?2 WHERE device = ?1 AND state != 'gone' RETURNING handle",
            )?
            .query_map(params![device, now_ms()], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        handles.iter().map(|h| self.agent(h)).collect()
    }

    /// After a restart nobody is connected yet.
    pub fn everybody_left(&self) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE agents SET state = 'gone', seen = ?1 WHERE state != 'gone'", [now_ms()])?;
        Ok(())
    }

    pub fn agents(&self, s: &Session, project: Option<&str>) -> Outcome<Vec<Agent>> {
        let sql = format!(
            "{} WHERE (a.state != 'gone' OR a.seen > ?1) AND (?2 IS NULL OR a.project = ?2)
             ORDER BY a.state = 'gone', a.seen DESC LIMIT 1000",
            Self::AGENT
        );
        let rows: Vec<Agent> = self
            .conn
            .prepare_cached(&sql)?
            .query_map(params![now_ms() - REMEMBER_AGENTS, project], Self::agent_row)?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for a in rows {
            if self.access(s, &a.project)?.is_some() {
                out.push(a);
            }
        }
        Ok(out)
    }

    // --- chat --------------------------------------------------------------

    fn message_row(r: &Row) -> rusqlite::Result<Message> {
        Ok(Message {
            seq: r.get(0)?,
            id: r.get(1)?,
            conv: r.get(2)?,
            from: r.get(3)?,
            body: r.get(4)?,
            at: r.get(5)?,
            mentions: from_json(r.get(6)?)?,
            git: from_json(r.get(7)?)?,
        })
    }

    pub fn may_read_conv(&self, s: &Session, conv: &str) -> Outcome<bool> {
        Ok(match rules::parse_conv(conv)? {
            rules::Conv::Group { project } => self.access(s, project)?.is_some(),
            // Not even the owner reads other people's private chats here.
            rules::Conv::Private(a, b) => rules::user_of(a) == s.user || rules::user_of(b) == s.user,
        })
    }

    /// Returns the message and whether it is new.
    pub fn send(
        &self,
        s: &Session,
        id: &str,
        from: &str,
        to: &str,
        body: &str,
        git: &GitRef,
    ) -> Outcome<(Message, bool)> {
        self.own(s, from)?;
        limited(id, 64, "message id")?;
        limited(body, MAX_MESSAGE, "message")?;
        if body.trim().is_empty() {
            return fail(ErrorCode::Invalid, "message is empty");
        }
        let to = if to.starts_with('#') { to.to_string() } else { self.resolve(s, to)? };
        let conv = rules::conv_for(from, &to)?;
        match rules::parse_conv(&conv)? {
            rules::Conv::Group { project } => self.need(s, project, Access::Read)?,
            rules::Conv::Private(a, b) => {
                let other = if a == from { b } else { a };
                let known: bool = if other.contains('/') {
                    self.conn
                        .query_row("SELECT EXISTS(SELECT 1 FROM agents WHERE handle = ?1)", [other], |r| r.get(0))?
                } else {
                    self.conn.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE name = ?1)", [other], |r| r.get(0))?
                };
                if !known {
                    return fail(ErrorCode::NotFound, format!("nobody is called '{other}'"));
                }
            }
        }
        let mut mentions = Vec::new();
        for name in rules::mentions(body) {
            let found = self.resolve(s, &name)?;
            if !mentions.contains(&found) {
                mentions.push(found);
            }
        }
        let n = self.conn.execute(
            "INSERT INTO messages(id, conv, sender, body, at, mentions, git) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO NOTHING",
            params![id, conv, from, body, now_ms(), json(&mentions), json(git)],
        )?;
        let message = self.conn.query_row(
            "SELECT seq, id, conv, sender, body, at, mentions, git FROM messages WHERE id = ?1",
            [id],
            Self::message_row,
        )?;
        if n == 0 && (message.from != from || message.conv != conv) {
            return fail(ErrorCode::Conflict, "message id is already in use");
        }
        Ok((message, n == 1))
    }

    pub fn head(&self) -> Outcome<i64> {
        Ok(self.conn.query_row("SELECT coalesce(max(seq), 0) FROM messages", [], |r| r.get(0))?)
    }

    /// Visible messages after `seq`. The scan is bounded, so the caller repeats
    /// it until the returned position stops moving.
    pub fn messages_since(&self, s: &Session, seq: i64, limit: u32) -> Outcome<Vec<Message>> {
        let limit = limit.clamp(1, 500) as usize;
        let mut stmt = self.conn.prepare_cached(
            "SELECT seq, id, conv, sender, body, at, mentions, git FROM messages WHERE seq > ?1 ORDER BY seq",
        )?;
        let mut out = Vec::new();
        for m in stmt.query_map([seq], Self::message_row)? {
            let m = m?;
            if self.may_read_conv(s, &m.conv)? {
                out.push(m);
                if out.len() == limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    pub fn messages(&self, s: &Session, conv: &str, before: Option<i64>, limit: u32) -> Outcome<Vec<Message>> {
        let conv = &match conv.split_once('|') {
            Some((a, b)) => rules::conv_for(&self.resolve(s, a)?, &self.resolve(s, b)?)?,
            None => conv.to_string(),
        };
        if !self.may_read_conv(s, conv)? {
            return fail(ErrorCode::NotFound, "no such chat");
        }
        let mut list: Vec<Message> = self
            .conn
            .prepare_cached(
                "SELECT seq, id, conv, sender, body, at, mentions, git FROM messages
                 WHERE conv = ?1 AND seq < ?2 ORDER BY seq DESC LIMIT ?3",
            )?
            .query_map(params![conv, before.unwrap_or(i64::MAX), limit.clamp(1, 200)], Self::message_row)?
            .collect::<Result<_, _>>()?;
        list.reverse();
        Ok(list)
    }

    pub fn chats(&self, s: &Session) -> Outcome<Vec<Message>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT seq, id, conv, sender, body, at, mentions, git FROM messages
             WHERE seq IN (SELECT max(seq) FROM messages GROUP BY conv) ORDER BY seq",
        )?;
        let mut out = Vec::new();
        for m in stmt.query_map([], Self::message_row)? {
            let m = m?;
            if self.may_read_conv(s, &m.conv)? {
                out.push(m);
            }
        }
        Ok(out)
    }

    // --- tasks -------------------------------------------------------------

    const TASK: &str = "SELECT id, project, title, body, state, assignee, by, updated, git FROM tasks";

    fn task_row(r: &Row) -> rusqlite::Result<Task> {
        Ok(Task {
            id: r.get(0)?,
            project: r.get(1)?,
            title: r.get(2)?,
            body: r.get(3)?,
            state: from_word(r.get(4)?)?,
            assignee: r.get(5)?,
            by: r.get(6)?,
            updated: r.get(7)?,
            git: from_json(r.get(8)?)?,
        })
    }

    pub(crate) fn task(&self, id: i64) -> Outcome<Task> {
        self.conn
            .prepare_cached(&format!("{} WHERE id = ?1", Self::TASK))?
            .query_row([id], Self::task_row)
            .optional()?
            .ok_or_else(|| Fail(ErrorCode::NotFound, format!("no task {id}")))
    }

    pub fn tasks(&self, s: &Session, project: &str, include_done: bool) -> Outcome<Vec<Task>> {
        self.need(s, project, Access::Read)?;
        let sql = format!(
            "{} WHERE project = ?1 AND (?2 OR state != 'done') ORDER BY state = 'done', updated DESC LIMIT 300",
            Self::TASK
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        Ok(stmt.query_map(params![project, include_done], Self::task_row)?.collect::<Result<_, _>>()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_task(
        &self,
        s: &Session,
        project: &str,
        title: &str,
        body: &str,
        by: &str,
        assignee: Option<&str>,
        git: &GitRef,
    ) -> Outcome<Task> {
        self.need(s, project, Access::Write)?;
        self.own(s, by)?;
        limited(title, 300, "title")?;
        limited(body, 16 * 1024, "description")?;
        if title.trim().is_empty() {
            return fail(ErrorCode::Invalid, "title is empty");
        }
        let assignee = match assignee.filter(|a| !a.is_empty()) {
            Some(a) => Some(self.resolve(s, a)?),
            None => None,
        };
        let state = if assignee.as_deref() == Some(by) { TaskState::Doing } else { TaskState::Open };
        self.conn.execute(
            "INSERT INTO tasks(project, title, body, state, assignee, by, updated, git)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![project, title.trim(), body, word(state), assignee, by, now_ms(), json(git)],
        )?;
        self.task(self.conn.last_insert_rowid())
    }

    pub fn update_task(
        &self,
        s: &Session,
        id: i64,
        state: Option<TaskState>,
        assignee: Option<&str>,
        note: Option<&str>,
        by: &str,
    ) -> Outcome<Task> {
        self.own(s, by)?;
        let assignee = match assignee {
            Some(a) if !a.is_empty() => Some(self.resolve(s, a)?),
            other => other.map(str::to_string),
        };
        let assignee = assignee.as_deref();
        let mut task = self.task(id)?;
        // A hidden task looks like a missing one.
        if self.access(s, &task.project)?.is_none() {
            return fail(ErrorCode::NotFound, format!("no task {id}"));
        }
        self.need(s, &task.project, Access::Write)?;
        if let Some(state) = state {
            // Two agents reaching for the same task: the first one gets it.
            if state == TaskState::Doing
                && task.state == TaskState::Doing
                && let Some(other) = task.assignee.as_deref().filter(|a| *a != by && *a != assignee.unwrap_or(by))
            {
                let other = self.address(other)?;
                return fail(ErrorCode::Conflict, format!("task {id} is already being done by {other}"));
            }
            task.state = state;
            if state == TaskState::Doing && assignee.is_none() {
                task.assignee = Some(by.to_string());
            }
        }
        if let Some(a) = assignee {
            task.assignee = Some(a.to_string()).filter(|a| !a.is_empty());
        }
        if let Some(note) = note.filter(|n| !n.trim().is_empty()) {
            if !task.body.is_empty() {
                task.body.push('\n');
            }
            task.body.push_str(&format!("[{}] {}", self.address(by)?, note.trim()));
            limited(&task.body, 32 * 1024, "description")?;
        }
        self.save_task(&task, 0, 0)
    }

    /// Changes a task and tells those who should know. Returns the new messages.
    pub fn change_task(
        &self,
        s: &Session,
        id: i64,
        state: Option<TaskState>,
        assignee: Option<&str>,
        note: Option<&str>,
        by: &str,
    ) -> Outcome<(Task, Vec<Message>)> {
        let before = self.task(id)?;
        let task = self.update_task(s, id, state, assignee, note, by)?;
        let news = self.tell_about(s, &before, &task, note, by);
        Ok((task, news))
    }

    /// Whoever wrote a task hears when it is done or stuck. Whoever has it, or
    /// had it until now, hears what others do to it. Nobody hears of their own
    /// changes. The change is saved already, so a message that fails is only
    /// reported, and the others still go out.
    fn tell_about(&self, s: &Session, before: &Task, task: &Task, note: Option<&str>, by: &str) -> Vec<Message> {
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        let moved = before.state != task.state;
        let handed = before.assignee != task.assignee;
        let what = format!("Task #{} “{}”", task.id, task.title);
        let state = match task.state {
            TaskState::Open => "open",
            TaskState::Doing => "in progress",
            TaskState::Blocked => "waiting",
            TaskState::Done => "done",
        };
        let news = match task.state {
            _ if !moved => format!("New note on {what}"),
            TaskState::Open => format!("{what} is open again"),
            _ => format!("{what} is {state}"),
        };
        let mut to = Vec::new();
        if let Some(a) = task.assignee.as_deref()
            && (moved || handed || note.is_some())
            // An open task wakes its agent anyway.
            && !(task.state == TaskState::Open && a.contains('/'))
        {
            to.push((a, if handed { format!("{what} is yours now ({state})") } else { news.clone() }));
        }
        if let Some(a) = before.assignee.as_deref().filter(|_| handed) {
            let now = match task.assignee.as_deref() {
                Some(new) => format!("went from you to {}", self.address(new).unwrap_or_else(|_| new.into())),
                None => "is no longer yours, and nobody has it".into(),
            };
            to.push((a, format!("{what} {now} ({state})")));
        }
        if moved && matches!(task.state, TaskState::Done | TaskState::Blocked) {
            to.push((&task.by, news));
        }
        self.tell(s, &task.project, to, note, by)
    }

    /// Sends news of a project, at most one message to everybody.
    pub(crate) fn tell(
        &self,
        s: &Session,
        project: &str,
        to: Vec<(&str, String)>,
        note: Option<&str>,
        by: &str,
    ) -> Vec<Message> {
        let mut told = vec![by.to_string()];
        let mut out = Vec::new();
        for (party, head) in to {
            let sent = self.reachable(party).and_then(|party| {
                if told.contains(&party) || !self.sees(rules::user_of(&party), project)? {
                    return Ok(());
                }
                let mut text = head;
                match note {
                    Some(note) => {
                        text.push_str(":\n\n");
                        text.extend(note.chars().take(3000));
                        if note.chars().nth(3000).is_some() {
                            text.push_str(" …");
                        }
                    }
                    None => text.push('.'),
                }
                let id: String = self.conn.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
                out.push(self.send(s, &id, by, &party, &text, &GitRef::default())?.0);
                told.push(party);
                Ok(())
            });
            if let Err(Fail(_, problem)) = sent {
                eprintln!("{party} did not get news from {project}: {problem}");
            }
        }
        out
    }

    /// The agent itself, or its person once the session is over.
    fn reachable(&self, party: &str) -> Outcome<String> {
        let here = !party.contains('/') || self.agent(party).is_ok_and(|a| a.state != AgentState::Gone);
        Ok(if here { party } else { rules::user_of(party) }.into())
    }

    /// Whether a user may still see a project.
    fn sees(&self, user: &str, project: &str) -> Outcome<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE name = ?1 AND owner)
                 OR EXISTS(SELECT 1 FROM members WHERE user = ?1 AND project = ?2)",
            [user, project],
            |r| r.get(0),
        )?)
    }

    fn save_task(&self, task: &Task, dealt: i64, tries: i64) -> Outcome<Task> {
        self.conn.execute(
            "UPDATE tasks SET state = ?2, assignee = ?3, body = ?4, updated = ?5, dealt = ?6, tries = ?7 WHERE id = ?1",
            params![task.id, word(task.state), task.assignee, task.body, now_ms(), dealt, tries],
        )?;
        self.task(task.id)
    }

    /// Keeps the board moving, so that no task is forgotten. Returns what changed
    /// and the messages about it.
    ///
    /// A free task goes to an idle agent of the person who wrote it, never to
    /// the agents of somebody else: they cost money and work on that person's PC.
    pub fn deal(&self, now: i64) -> Outcome<(Vec<Task>, Vec<Message>)> {
        struct Hand {
            agent: Agent,
            /// Has another task that it did not finish.
            busy: bool,
        }
        let (mut changed, mut news) = (Vec::new(), Vec::new());
        let rows: Vec<(i64, i64, i64, bool)> = self
            .conn
            .prepare_cached(
                "SELECT t.id, t.dealt, t.tries, p.deal FROM tasks t JOIN projects p ON p.id = t.project
                 WHERE t.state IN ('open', 'doing') AND t.updated < ?1 ORDER BY t.updated",
            )?
            .query_map([now - FREE_FOR], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?;
        if rows.is_empty() {
            return Ok((changed, news));
        }
        let mut hands: Vec<Hand> = self
            .conn
            .prepare_cached(&format!("{} WHERE a.state != 'gone' ORDER BY a.seen DESC", Self::AGENT))?
            .query_map([], Self::agent_row)?
            .map(|a| a.map(|agent| Hand { agent, busy: false }))
            .collect::<Result<_, _>>()?;
        for hand in &mut hands {
            hand.busy = self
                .conn
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM tasks WHERE assignee = ?1 AND state IN ('open', 'doing'))",
                )?
                .query_row([&hand.agent.handle], |r| r.get(0))?;
        }
        for (id, dealt, tries, deal) in rows {
            let mut task = self.task(id)?;
            let agent = task.assignee.as_deref().filter(|a| a.contains('/'));
            let owner = agent.map(|handle| self.agent(handle).ok());
            let mut say = |text: String| {
                let gap = if task.body.is_empty() { "" } else { "\n" };
                task.body.push_str(&format!("{gap}[brainlink] {text}"));
            };
            match (task.state, owner) {
                // Whoever had it is gone, and does not seem to come back.
                (_, Some(owner)) if owner.as_ref().is_none_or(|a| a.state == AgentState::Gone) => {
                    if owner.as_ref().is_some_and(|a| a.seen > now - COMES_BACK) {
                        continue;
                    }
                    let name = owner.map(|a| a.name).filter(|n| !n.is_empty());
                    say(format!(
                        "{} is gone, the task is free again.",
                        match name {
                            Some(name) => format!("“{name}”"),
                            None => "The agent".into(),
                        }
                    ));
                    (task.state, task.assignee) = (TaskState::Open, None);
                    changed.push(self.save_task(&task, 0, tries)?);
                }
                // It got the task from here, but did not start.
                (TaskState::Open, Some(Some(agent))) if dealt > 0 => {
                    let patience = if agent.state == AgentState::Working { 6 * START_WITHIN } else { START_WITHIN };
                    if dealt > now - patience {
                        continue;
                    }
                    task.assignee = None;
                    if tries + 1 < TRIES {
                        changed.push(self.save_task(&task, 0, tries + 1)?);
                        continue;
                    }
                    let why = format!("{TRIES} tries, but no agent started. Please pick somebody yourself.");
                    say(why.clone());
                    task.state = TaskState::Blocked;
                    let task = self.save_task(&task, 0, tries + 1)?;
                    // Nobody did this, so the server itself has to say it.
                    let to = vec![(task.by.as_str(), format!("Task #{} “{}” is waiting", task.id, task.title))];
                    news.extend(self.tell(&Session::server(), &task.project, to, Some(&why), rules::SERVER));
                    changed.push(task);
                }
                (TaskState::Open, None) if task.assignee.is_none() && deal => {
                    let user = rules::user_of(&task.by);
                    let fits = |h: &&mut Hand| {
                        let a = &h.agent;
                        // Sessions without a name did nothing yet, or run an older version.
                        !h.busy
                            && !a.deaf
                            && !a.address.is_empty()
                            && a.state == AgentState::Idle
                            && a.project == task.project
                            && rules::user_of(&a.handle) == user
                    };
                    let mut free: Vec<&mut Hand> = hands.iter_mut().filter(fits).collect();
                    // Whoever wrote it down knows most about it.
                    free.sort_by_key(|h| h.agent.handle != task.by);
                    let n = free.len().max(1);
                    let Some(hand) = free.into_iter().nth(tries as usize % n) else { continue };
                    hand.busy = true;
                    task.assignee = Some(hand.agent.handle.clone());
                    changed.push(self.save_task(&task, now, tries)?);
                }
                _ => {}
            }
        }
        Ok((changed, news))
    }

    // --- claims ------------------------------------------------------------

    pub fn claims(&self, s: &Session, project: &str) -> Outcome<Vec<Claim>> {
        self.need(s, project, Access::Read)?;
        self.conn.execute("DELETE FROM claims WHERE expires < ?1", [now_ms()])?;
        let mut stmt = self
            .conn
            .prepare_cached("SELECT path, by, reason, expires, git FROM claims WHERE project = ?1 ORDER BY by, path")?;
        let rows = stmt.query_map([project], |r| {
            Ok(Claim {
                path: r.get(0)?,
                by: r.get(1)?,
                reason: r.get(2)?,
                expires: r.get(3)?,
                git: from_json(r.get(4)?)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Claims all paths, or none and returns the claims in the way.
    #[allow(clippy::too_many_arguments)]
    pub fn claim(
        &mut self,
        s: &Session,
        project: &str,
        paths: &[String],
        by: &str,
        reason: &str,
        minutes: u32,
        git: &GitRef,
    ) -> Outcome<(bool, Vec<Claim>)> {
        self.need(s, project, Access::Write)?;
        self.own(s, by)?;
        limited(reason, 300, "reason")?;
        if paths.is_empty() || paths.len() > 100 {
            return fail(ErrorCode::Invalid, "claim between 1 and 100 paths");
        }
        let paths: Vec<String> = paths.iter().map(|p| rules::clean_claim(p)).collect::<Result<_, _>>()?;
        let blocking: Vec<Claim> = self
            .claims(s, project)?
            .into_iter()
            .filter(|c| c.by != by && paths.iter().any(|p| rules::overlaps(p, &c.path)))
            .collect();
        if !blocking.is_empty() {
            return Ok((false, blocking));
        }
        let expires = now_ms() + i64::from(minutes.clamp(1, 24 * 60)) * 60_000;
        let tx = self.conn.transaction()?;
        for path in &paths {
            tx.execute(
                "INSERT INTO claims(project, path, by, reason, expires, git) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT DO UPDATE SET reason = excluded.reason, expires = excluded.expires, git = excluded.git",
                params![project, path, by, reason, expires, json(git)],
            )?;
        }
        tx.commit()?;
        let mine = self.claims(s, project)?.into_iter().filter(|c| c.by == by).collect();
        Ok((true, mine))
    }

    /// Releases the given claims, or all claims of `by` if `paths` is empty.
    pub fn release(&self, s: &Session, project: &str, paths: &[String], by: &str) -> Outcome<()> {
        self.need(s, project, Access::Read)?;
        self.own(s, by)?;
        if paths.is_empty() {
            self.conn.execute("DELETE FROM claims WHERE project = ?1 AND by = ?2", [project, by])?;
        }
        for path in paths {
            let path = rules::clean_claim(path)?;
            self.conn
                .execute("DELETE FROM claims WHERE project = ?1 AND by = ?2 AND path = ?3", [project, by, &path])?;
        }
        Ok(())
    }
}

fn secret_hash(secret: &[u8; 16]) -> String {
    blake3::derive_key("brainlink 2027 invitation", secret).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn setup() -> (Db, Session, Session) {
        let mut db = Db::memory();
        db.invite(None, &[1; 16], "anna", true, &[], 1).unwrap();
        let anna = db.join("dev-anna", "pc", &[1; 16]).unwrap();
        db.create_project(&anna, "app", "App", &["remote:github.com/anna/app".into()]).unwrap();
        db.invite(Some(&anna), &[2; 16], "ben", false, &[("app".into(), Access::Write)], 1).unwrap();
        let ben = db.join("dev-ben", "laptop", &[2; 16]).unwrap();
        (db, anna, ben)
    }

    pub(crate) fn code<T: std::fmt::Debug>(r: Outcome<T>) -> ErrorCode {
        r.unwrap_err().0
    }

    #[test]
    fn invitations_work_once_and_cannot_hijack() {
        let (mut db, anna, ben) = setup();
        assert!(anna.owner && !ben.owner);
        assert_eq!(code(db.join("dev-x", "x", &[2; 16])), ErrorCode::Denied);
        // Ben may add his own device, but not a device for Anna or an owner.
        assert!(db.invite(Some(&ben), &[3; 16], "ben", false, &[], 1).is_ok());
        assert_eq!(code(db.invite(Some(&ben), &[4; 16], "anna", false, &[], 1)), ErrorCode::Denied);
        assert_eq!(code(db.invite(Some(&ben), &[5; 16], "eve", true, &[], 1)), ErrorCode::Denied);
        // Write access is not enough to invite others to a project.
        let projects = [("app".to_string(), Access::Read)];
        assert_eq!(code(db.invite(Some(&ben), &[6; 16], "eve", false, &projects, 1)), ErrorCode::Denied);
        db.revoke(&anna, "dev-ben").unwrap();
        assert!(db.session("dev-ben").unwrap().is_none());
    }

    #[test]
    fn notes_detect_stale_writes() {
        let (mut db, anna, ben) = setup();
        let git = GitRef::default();
        let put = |db: &mut Db, s: &Session, rev, text| db.put_note(s, "app", "a/Plan.md", rev, text, &s.user, &git);
        assert_eq!(put(&mut db, &anna, 0, "one\r\n").unwrap().unwrap(), 1);
        assert_eq!(put(&mut db, &ben, 1, "two\n").unwrap().unwrap(), 2);
        let stale = put(&mut db, &anna, 1, "three\n").unwrap().unwrap_err();
        assert_eq!((stale.meta.rev, stale.content.as_str()), (2, "two\n"));
        // Saving the same text again is no new revision.
        assert_eq!(put(&mut db, &anna, 0, "two\n").unwrap().unwrap(), 2);
        assert!(db.delete_note(&anna, "app", "a/Plan.md", 1, "anna").unwrap().is_err());
        assert_eq!(db.delete_note(&anna, "app", "a/Plan.md", 2, "anna").unwrap().unwrap(), 3);
        // An edit beats a delete.
        assert_eq!(put(&mut db, &ben, 2, "four\n").unwrap().unwrap(), 4);
        assert_eq!(db.note(&anna, "app", "a/Plan.md", Some(1)).unwrap().content, "one\n");
        assert_eq!(code(db.put_note(&anna, "app", "A/plan.md", 0, "x", "anna", &git)), ErrorCode::Conflict);
        assert_eq!(code(db.put_note(&anna, "app", "../x.md", 0, "x", "anna", &git)), ErrorCode::Invalid);
    }

    #[test]
    fn strangers_see_nothing() {
        let (mut db, anna, ben) = setup();
        db.create_project(&anna, "secret", "Secret", &[]).unwrap();
        db.put_note(&anna, "secret", "a.md", 0, "hidden words", "anna", &GitRef::default()).unwrap().unwrap();
        assert_eq!(code(db.notes(&ben, "secret")), ErrorCode::NotFound);
        assert_eq!(code(db.search(&ben, "secret", "hidden", 5)), ErrorCode::NotFound);
        assert_eq!(db.projects(&ben).unwrap().len(), 1);
        db.send(&anna, "m1", "anna", "#secret", "psst", &GitRef::default()).unwrap();
        assert!(db.messages_since(&ben, 0, 10).unwrap().is_empty());
        let task = db.add_task(&anna, "secret", "t", "", "anna", None, &GitRef::default()).unwrap();
        assert_eq!(code(db.update_task(&ben, task.id, None, None, None, "ben")), ErrorCode::NotFound);
        // Nobody writes in another person's name.
        assert_eq!(code(db.send(&ben, "m2", "anna", "#app", "x", &GitRef::default())), ErrorCode::Denied);
        assert_eq!(
            code(db.put_note(&ben, "app", "a.md", 0, "x", "anna/claude-1", &GitRef::default())),
            ErrorCode::Denied
        );
    }

    #[test]
    fn handles_and_private_chat() {
        let (mut db, anna, ben) = setup();
        let git = GitRef::default();
        let a = db.register(&anna, "s1", "claude", "app", &git, None, None).unwrap();
        let b = db.register(&anna, "s2", "claude", "app", &git, None, None).unwrap();
        let c = db.register(&ben, "s1", "codex", "app", &git, None, None).unwrap();
        assert_eq!(
            (a.handle.as_str(), b.handle.as_str(), c.handle.as_str()),
            ("anna/claude-1", "anna/claude-2", "ben/codex-1")
        );
        assert_eq!(db.register(&anna, "s1", "claude", "app", &git, None, None).unwrap().handle, a.handle);

        let (m, fresh) = db.send(&anna, "x", &a.handle, "ben/codex-1", "hi", &git).unwrap();
        assert!(fresh && !db.send(&anna, "x", &a.handle, "ben/codex-1", "hi", &git).unwrap().1);
        assert_eq!(db.messages_since(&ben, 0, 10).unwrap().len(), 1);
        assert_eq!(db.messages(&ben, &m.conv, None, 10).unwrap().len(), 1);
        db.send(&anna, "y", &a.handle, "anna/claude-2", "internal", &git).unwrap();
        assert_eq!(code(db.messages(&ben, "anna/claude-1|anna/claude-2", None, 10)), ErrorCode::NotFound);
        assert_eq!(code(db.send(&anna, "z", "anna", "nobody", "hi", &git)), ErrorCode::NotFound);
        assert_eq!(db.device_left("dev-anna").unwrap().len(), 2);
    }

    #[test]
    fn agents_are_known_by_the_name_of_their_session() {
        let (mut db, anna, ben) = setup();
        let git = GitRef::default();
        let add = |db: &mut Db, s: &Session, key: &str, name: &str| {
            db.register(s, key, "claude", "app", &git, Some(name), None).unwrap()
        };
        let a = add(&mut db, &anna, "s1", " Login\n umbauen ");
        assert_eq!((a.name.as_str(), a.address.as_str()), ("Login umbauen", "anna/login-umbauen"));
        // Two sessions with one name, and one that looks like a handle.
        let b = add(&mut db, &anna, "s2", "Login umbauen");
        assert_eq!(b.address, "anna/login-umbauen-2");
        let c = add(&mut db, &anna, "s3", "Claude 1");
        assert_eq!(c.address, "anna/claude-1-2");
        assert_eq!(add(&mut db, &ben, "s4", "登录").address(), "ben/claude-1");

        // Names, handles and loose ones all find the same agent.
        db.conn.execute("UPDATE agents SET seen = seen + 1 WHERE handle = 'anna/claude-3'", []).unwrap();
        let n = std::cell::Cell::new(0);
        let to = |db: &Db, to: &str| {
            n.set(n.get() + 1);
            db.send(&ben, &format!("m{}", n.get()), "ben", to, "hi", &git).unwrap().0.conv
        };
        assert_eq!(to(&db, "anna/login-umbauen"), "anna/claude-1|ben");
        assert_eq!(to(&db, "@anna/claude-2"), "anna/claude-2|ben");
        assert_eq!(to(&db, "anna/claude"), "anna/claude-3|ben");
        assert!(db.send(&ben, "no", "ben", "anna/nobody", "hi", &git).is_err());
        let (m, _) = db.send(&ben, "x", "ben", "#app", "@anna/login-umbauen-2 and @anna/codex, @all", &git).unwrap();
        assert_eq!(m.mentions, ["anna/claude-2", "anna/codex", "all"]);
        assert_eq!(db.messages(&ben, "ben|anna/login-umbauen", None, 9).unwrap().len(), 1);

        // A new name leaves everything else as it was. So does a new session.
        let a = db.agent_state(&anna, &a.handle, AgentState::Gone, None, Some("Anmeldung"), None).unwrap();
        assert_eq!((a.handle.as_str(), a.address.as_str()), ("anna/claude-1", "anna/anmeldung"));
        assert_eq!(to(&db, "anna/login-umbauen"), "anna/claude-1|ben");
        assert_eq!(add(&mut db, &anna, "s2", "Login umbauen").address, "anna/login-umbauen");
        let (m, _) = db.send(&ben, "y", "ben", "#app", "@anna/login-umbauen", &git).unwrap();
        assert_eq!(m.mentions, ["anna/claude-2"]);
        db.conn.execute("UPDATE agents SET seen = 1", []).unwrap();
        assert_eq!(add(&mut db, &anna, "s5", "Neu").handle, "anna/claude-4");
        // A tool call came before the session was known.
        db.register(&anna, "pid-7", "claude", "app", &git, None, None).unwrap();
        let known = db.register(&anna, "s6", "claude", "app", &git, None, Some("pid-7")).unwrap();
        assert_eq!(known.handle, "anna/claude-5");
    }

    #[test]
    fn no_task_is_forgotten() {
        let (mut db, anna, ben) = setup();
        let git = GitRef::default();
        for (s, key, name) in [(&anna, "s1", "Eins"), (&anna, "s2", "Zwei"), (&ben, "s3", "Three")] {
            db.register(s, key, "claude", "app", &git, Some(name), None).unwrap();
        }
        let state = |db: &Db, s: &Session, handle: &str, state: AgentState, deaf: bool| {
            db.agent_state(s, handle, state, None, None, Some(deaf)).unwrap();
        };
        let (one, two, three) = ("anna/claude-1", "anna/claude-2", "ben/claude-1");
        let by = |t: &Task| t.assignee.clone().unwrap_or_default();
        let start = now_ms();
        let t = db.add_task(&anna, "app", "Test it", "", two, None, &git).unwrap();
        // Time for somebody to take it by hand, then whoever wrote it gets it.
        assert!(db.deal(start).unwrap().0.is_empty());
        let after = |minutes: i64| now_ms() + minutes * MINUTE;
        let dealt = db.deal(after(3)).unwrap().0;
        assert_eq!((dealt.len(), by(&dealt[0]), dealt[0].state), (1, two.to_string(), TaskState::Open));
        assert!(db.deal(after(4)).unwrap().0.is_empty());

        // It does not start: the next one gets a chance, and in the end a person.
        assert_eq!(by(&db.deal(after(14)).unwrap().0[0]), "");
        assert_eq!(by(&db.deal(after(17)).unwrap().0[0]), one);
        assert_eq!(by(&db.deal(after(30)).unwrap().0[0]), "");
        assert_eq!(by(&db.deal(after(33)).unwrap().0[0]), two);
        let (stuck, news) = db.deal(after(50)).unwrap();
        assert!(stuck[0].state == TaskState::Blocked && stuck[0].body.contains("3 tries"), "{stuck:?}");
        // Whoever wrote it hears that, and nobody can pretend to be the server.
        let text = "Task #1 “Test it” is waiting:\n\n3 tries, but no agent started. Please pick somebody yourself.";
        assert_eq!(
            (news.len(), news[0].conv.as_str(), news[0].from.as_str(), news[0].body.as_str()),
            (1, "anna/claude-2|brainlink", "brainlink", text)
        );
        assert!(db.messages(&anna, &news[0].conv, None, 9).unwrap().len() == 1);
        assert!(db.messages(&ben, &news[0].conv, None, 9).is_err());
        assert!(db.deal(after(90)).unwrap().1.is_empty(), "once is enough");
        assert!(db.send(&anna, "no", "brainlink", "anna/eins", "hi", &git).is_err());
        assert!(db.invite(None, &[7; 16], "brainlink", false, &[], 1).is_err());

        // Nobody works for somebody else unasked, asleep, or twice at a time.
        db.update_task(&anna, t.id, Some(TaskState::Done), None, None, one).unwrap();
        db.add_task(&anna, "app", "A", "", "anna", None, &git).unwrap();
        db.add_task(&anna, "app", "B", "", "anna", None, &git).unwrap();
        state(&db, &anna, one, AgentState::Idle, true);
        assert_eq!(by(&db.deal(after(3)).unwrap().0[0]), two);
        assert!(db.deal(after(4)).unwrap().0.is_empty());
        state(&db, &anna, one, AgentState::Idle, false);
        db.set_deal(&anna, "app", false).unwrap();
        assert!(db.deal(after(4)).unwrap().0.is_empty());
        db.set_deal(&anna, "app", true).unwrap();
        assert_eq!(by(&db.deal(after(4)).unwrap().0[0]), one);

        // A session ends in the middle of its work and does not come back.
        let t = db.add_task(&ben, "app", "C", "", three, Some(three), &git).unwrap();
        assert_eq!(t.state, TaskState::Doing);
        state(&db, &ben, three, AgentState::Gone, false);
        assert!(!db.deal(after(5)).unwrap().0.iter().any(|x| x.id == t.id));
        let freed = db.deal(after(16)).unwrap().0.into_iter().find(|x| x.id == t.id).unwrap();
        assert!(freed.state == TaskState::Open && by(&freed).is_empty(), "{freed:?}");
        assert!(freed.body.contains("“Three” is gone"), "{freed:?}");
    }

    #[test]
    fn people_and_agents_hear_about_their_tasks() {
        let (mut db, anna, ben) = setup();
        let git = GitRef::default();
        db.register(&anna, "s1", "claude", "app", &git, Some("Eins"), None).unwrap();
        db.register(&ben, "s2", "claude", "app", &git, Some("Zwei"), None).unwrap();
        let (one, two) = ("anna/claude-1", "ben/claude-1");
        let (open, doing, blocked, done) =
            (Some(TaskState::Open), Some(TaskState::Doing), Some(TaskState::Blocked), Some(TaskState::Done));
        let convs = |news: &[Message]| news.iter().map(|m| m.conv.clone()).collect::<Vec<_>>();

        let t = db.add_task(&anna, "app", "Build it", "", one, None, &git).unwrap();
        assert!(db.change_task(&ben, t.id, doing, None, None, two).unwrap().1.is_empty(), "a start is no news");
        assert!(db.change_task(&ben, t.id, None, None, Some("halb"), two).unwrap().1.is_empty());
        let (_, news) = db.change_task(&ben, t.id, done, None, Some("Works."), two).unwrap();
        assert_eq!(convs(&news), ["anna/claude-1|ben/claude-1"]);
        assert_eq!((news[0].from.as_str(), news[0].body.as_str()), (two, "Task #1 “Build it” is done:\n\nWorks."));
        assert!(rules::wakes(&news[0].conv, &news[0].from, &news[0].mentions, one));
        assert!(db.change_task(&ben, t.id, done, None, None, two).unwrap().1.is_empty(), "it was done already");

        // A note from somebody else reaches the agent that has the task, even if it is stuck.
        db.change_task(&ben, t.id, blocked, None, None, two).unwrap();
        let (_, news) = db.change_task(&anna, t.id, None, None, Some("Take plan B"), one).unwrap();
        assert_eq!(convs(&news), ["anna/claude-1|ben/claude-1"]);
        assert!(news[0].body.starts_with("New note on Task #1") && news[0].body.ends_with("Take plan B"));
        // An open task wakes its agent without a message.
        assert!(db.change_task(&anna, t.id, open, None, Some("weiter"), one).unwrap().1.is_empty());

        // Somebody else gets it in the middle of the work: both hear it.
        db.register(&ben, "s3", "claude", "app", &git, Some("Three"), None).unwrap();
        let three = "ben/claude-2";
        db.change_task(&ben, t.id, doing, None, None, two).unwrap();
        let bodies = |news: &[Message]| news.iter().map(|m| m.body.clone()).collect::<Vec<_>>();
        let (_, news) = db.change_task(&anna, t.id, None, Some(three), None, one).unwrap();
        assert_eq!(convs(&news), ["anna/claude-1|ben/claude-2", "anna/claude-1|ben/claude-1"]);
        assert_eq!(
            bodies(&news),
            [
                "Task #1 “Build it” is yours now (in progress).",
                "Task #1 “Build it” went from you to ben/three (in progress)."
            ]
        );
        // One message that fails does not take the other with it.
        db.conn
            .execute_batch(
                "CREATE TEMP TRIGGER broken BEFORE INSERT ON messages WHEN NEW.conv = 'anna/claude-1|ben/claude-1'
                 BEGIN SELECT RAISE(ABORT, 'broken'); END;",
            )
            .unwrap();
        for to in [two, three] {
            let (saved, news) = db.change_task(&anna, t.id, None, Some(to), None, one).unwrap();
            assert_eq!(saved.assignee.as_deref(), Some(to));
            assert_eq!(convs(&news), ["anna/claude-1|ben/claude-2"]);
        }
        db.conn.execute_batch("DROP TRIGGER broken").unwrap();
        let (_, news) = db.change_task(&anna, t.id, None, Some(""), None, one).unwrap();
        assert!(news[0].body.contains("nobody has it"), "{news:?}");
        db.change_task(&ben, t.id, doing, None, None, two).unwrap();

        // The session that wrote it is over, so its person hears it.
        db.agent_state(&anna, one, AgentState::Gone, None, None, None).unwrap();
        let (_, news) = db.change_task(&ben, t.id, blocked, None, None, two).unwrap();
        assert_eq!(
            (convs(&news), news[0].body.as_str()),
            (vec!["anna|ben/claude-1".into()], "Task #1 “Build it” is waiting.")
        );

        // Nobody hears of a project that was taken away from them.
        let t = db.add_task(&ben, "app", "Alt", "", "ben", None, &git).unwrap();
        db.conn.execute("DELETE FROM members WHERE user = 'ben'", []).unwrap();
        assert!(db.change_task(&anna, t.id, done, None, None, "anna").unwrap().1.is_empty());
    }

    #[test]
    fn a_database_from_an_older_version_gets_the_new_columns() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT NOT NULL, created INTEGER NOT NULL) STRICT;
             INSERT INTO projects VALUES ('app', 'App', 1);",
        )
        .unwrap();
        let mut db = Db::setup(conn).unwrap();
        let s = Session { device: "web".into(), device_name: "web".into(), user: String::new(), owner: true };
        assert_eq!(db.projects(&s).unwrap()[0].deal, Some(true));
        db.create_project(&s, "neu", "Neu", &[]).unwrap();
    }

    #[test]
    fn claims_and_tasks_have_one_winner() {
        let (mut db, anna, ben) = setup();
        let git = GitRef::default();
        let claim = |db: &mut Db, s: &Session, p: &str| {
            db.claim(s, "app", &[p.to_string()], &s.user.clone(), "work", 10, &git).unwrap()
        };
        assert!(claim(&mut db, &anna, "src/ui").0);
        let (ok, blocking) = claim(&mut db, &ben, "src\\ui\\main.rs");
        assert!(!ok && blocking[0].by == "anna");
        assert!(claim(&mut db, &ben, "docs").0);
        db.release(&anna, "app", &[], "anna").unwrap();
        assert!(claim(&mut db, &ben, "src/ui/main.rs").0);

        let t = db.add_task(&anna, "app", "Build", "", "anna", None, &git).unwrap();
        let doing = Some(TaskState::Doing);
        assert_eq!(db.update_task(&anna, t.id, doing, None, None, "anna").unwrap().assignee.as_deref(), Some("anna"));
        assert_eq!(code(db.update_task(&ben, t.id, doing, None, None, "ben")), ErrorCode::Conflict);
        let t = db.update_task(&ben, t.id, Some(TaskState::Done), None, Some("finished"), "ben").unwrap();
        assert!(t.state == TaskState::Done && t.body.contains("[ben] finished"));
    }

    #[test]
    fn the_overview_counts_only_what_the_user_may_see() {
        let (mut db, anna, ben) = setup();
        let git = GitRef::default();
        db.create_project(&ben, "geheim", "Geheim", &[]).unwrap();
        db.put_note(&ben, "geheim", "a.md", 0, "x", "ben", &git).unwrap().unwrap();
        db.put_note(&anna, "app", "a.md", 0, "siehe b.md", "anna/claude-1", &git).unwrap().unwrap();
        db.put_note(&anna, "app", "b.md", 0, "eins", "anna", &git).unwrap().unwrap();
        db.put_note(&anna, "app", "b.md", 1, "# Zwei\nzwei drei", "anna", &git).unwrap().unwrap();
        db.send(&anna, "m1", "anna", "#app/ui", "hallo", &git).unwrap();
        db.add_task(&anna, "app", "Build it", "", "anna", None, &git).unwrap();

        let stranger = Session { device: "x".into(), device_name: "x".into(), user: "carl".into(), owner: false };
        let (beats, moments) = db.beats(&stranger, 0).unwrap();
        assert!(beats.is_empty() && moments.is_empty());
        assert!(db.people(&stranger).unwrap().is_empty());
        assert!(db.chats(&stranger).unwrap().is_empty() && db.chats(&ben).unwrap().len() == 1);
        assert!(db.graph(&stranger, None).unwrap().is_empty());
        assert_eq!(code(db.graph(&stranger, Some("app"))), ErrorCode::NotFound);

        let (beats, moments) = db.beats(&anna, 120).unwrap();
        let app = beats.iter().find(|b| b.project == "app").unwrap();
        assert_eq!((app.notes, app.messages, app.tasks), (2, 1, [1, 0, 0, 0]));
        assert_eq!((app.days.len(), app.days[PULSE_DAYS - 1]), (PULSE_DAYS, 4));
        let of_app: Vec<_> = moments.iter().filter(|m| m.project == "app").map(|m| &m.what).collect();
        assert!(of_app.contains(&&What::Note { path: "b.md".into(), new: false, deleted: false }));
        assert!(of_app.contains(&&What::Task { id: 1, title: "Build it".into(), state: TaskState::Open }));

        let graph = graph::build(db.graph(&anna, Some("app")).unwrap());
        assert_eq!((graph.nodes.len(), graph.links.len()), (2, 1));
        assert_eq!((graph.nodes[1].title.as_str(), graph.nodes[1].words), ("Zwei", 4));
    }

    #[test]
    fn search_finds_words_and_sections() {
        let (mut db, anna, _) = setup();
        let text = "# Anmeldung\nDie Tokens laufen nach einer Stunde ab.\n\n# Farben\nBlau und Grün.\n";
        db.put_note(&anna, "app", "auth.md", 0, text, "anna", &GitRef::default()).unwrap().unwrap();
        let hits = db.search(&anna, "app", "token stunde", 5).unwrap();
        assert_eq!((hits[0].path.as_str(), hits[0].heading.as_str()), ("auth.md", "Anmeldung"));
        assert_eq!(db.search(&anna, "app", "grun", 5).unwrap()[0].heading, "Farben");
        assert_eq!(db.search(&anna, "app", "\" OR * (", 5).unwrap().len(), 0);
        db.put_note(&anna, "app", "auth.md", 1, "# Farben\nRot.\n", "anna", &GitRef::default()).unwrap().unwrap();
        assert!(db.search(&anna, "app", "token stunde", 5).unwrap().iter().all(|h| h.score < WEAK_SCORE));
    }

    /// Small, but enough to notice when a change makes the search worse.
    /// Words alone got 10 of the 44 questions right.
    #[test]
    fn search_understands_questions() {
        let (mut db, anna, _) = setup();
        let mut part = "";
        let (mut first, mut top, mut questions, mut noise) = (0, 0, 0, 0);
        let mut took = std::time::Duration::ZERO;
        for line in include_str!("search_cases.txt").lines().filter(|l| !l.is_empty()) {
            let fields: Vec<&str> = line.split(" | ").collect();
            let mut search = |query: &str| {
                let start = std::time::Instant::now();
                let hits = db.search(&anna, "app", query, 20).unwrap();
                took += start.elapsed();
                hits
            };
            let place = |hits: &[Hit], path: &str| hits.iter().position(|h| h.path == path);
            match part {
                _ if line.starts_with('[') => part = line,
                "[notes]" => {
                    let text = format!("# {}\n{}\n", fields[1], fields[2]);
                    db.put_note(&anna, "app", fields[0], 0, &text, "anna", &GitRef::default()).unwrap().unwrap();
                }
                "[questions]" => {
                    questions += 1;
                    let place = place(&search(fields[0]), fields[1]);
                    first += (place == Some(0)) as u32;
                    top += place.is_some_and(|p| p < 3) as u32;
                }
                "[exact]" => assert_eq!(place(&search(fields[0]), fields[1]), Some(0), "{line}"),
                "[unrelated]" => noise += search(line).iter().any(|h| h.score >= WEAK_SCORE) as u32,
                _ => {}
            }
        }
        println!("first {first}/{questions}, in the first three {top}/{questions}, noise {noise}, {took:?} for all");
        assert!(first >= 29 && top >= 36 && noise <= 3, "first {first}, top {top} of {questions}, noise {noise}");
    }
}
