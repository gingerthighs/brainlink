//! What the service remembers between runs: the last synced state of every
//! note, a copy of the chat, agent sessions and messages waiting to be sent.

use anyhow::Result;
use brainlink_proto::*;
use rusqlite::{Connection, OptionalExtension, params};

const SCHEMA: &str = "
PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-2000;
CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS notes (
  project TEXT NOT NULL, path TEXT NOT NULL, rev INTEGER NOT NULL, hash TEXT NOT NULL,
  deleted INTEGER NOT NULL, content TEXT NOT NULL,
  mtime INTEGER NOT NULL DEFAULT 0, size INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (project, path)) STRICT;
CREATE TABLE IF NOT EXISTS messages (
  seq INTEGER PRIMARY KEY, conv TEXT NOT NULL, data TEXT NOT NULL) STRICT;
CREATE INDEX IF NOT EXISTS messages_conv ON messages(conv, seq);
CREATE TABLE IF NOT EXISTS outbox (
  n INTEGER PRIMARY KEY AUTOINCREMENT, data TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS sessions (
  key TEXT PRIMARY KEY, handle TEXT NOT NULL, project TEXT NOT NULL, cursor INTEGER NOT NULL,
  used INTEGER NOT NULL, agent TEXT) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS links (root TEXT PRIMARY KEY, project TEXT NOT NULL) STRICT, WITHOUT ROWID;
";

/// Chat messages kept on this PC.
const KEEP_MESSAGES: i64 = 5000;

pub struct Store {
    conn: Connection,
}

/// The state of a note when this PC and the server last agreed on it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Base {
    pub rev: i64,
    pub hash: String,
    pub deleted: bool,
    pub content: String,
    /// File time and size at that moment, to skip unchanged files quickly.
    pub stamp: (i64, i64),
}

impl Store {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        // Databases up to 0.4.0 do not have it.
        let sql = "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name = 'agent')";
        if !conn.query_row(sql, [], |r| r.get::<_, bool>(0))? {
            conn.execute_batch("ALTER TABLE sessions ADD COLUMN agent TEXT")?;
        }
        Ok(Self { conn })
    }

    pub fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO kv(key, value) VALUES (?1, ?2)", [key, value])?;
        Ok(())
    }

    pub fn base(&self, project: &str, path: &str) -> Result<Option<Base>> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT rev, hash, deleted, content, mtime, size FROM notes WHERE project = ?1 AND path = ?2",
            )?
            .query_row([project, path], |r| {
                Ok(Base {
                    rev: r.get(0)?,
                    hash: r.get(1)?,
                    deleted: r.get(2)?,
                    content: r.get(3)?,
                    stamp: (r.get(4)?, r.get(5)?),
                })
            })
            .optional()?)
    }

    /// Path, revision, deleted and stamp of all notes, without their content.
    pub fn bases(&self, project: &str) -> Result<Vec<(String, i64, bool, (i64, i64))>> {
        let mut stmt =
            self.conn.prepare_cached("SELECT path, rev, deleted, mtime, size FROM notes WHERE project = ?1")?;
        let rows = stmt.query_map([project], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, (r.get(3)?, r.get(4)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_base(&self, project: &str, path: &str, base: &Base) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT OR REPLACE INTO notes(project, path, rev, hash, deleted, content, mtime, size)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![
                project,
                path,
                base.rev,
                base.hash,
                base.deleted,
                base.content,
                base.stamp.0,
                base.stamp.1
            ])?;
        Ok(())
    }

    pub fn set_stamp(&self, project: &str, path: &str, stamp: (i64, i64)) -> Result<()> {
        self.conn
            .prepare_cached("UPDATE notes SET mtime = ?3, size = ?4 WHERE project = ?1 AND path = ?2")?
            .execute(params![project, path, stamp.0, stamp.1])?;
        Ok(())
    }

    pub fn forget_project(&self, project: &str) -> Result<()> {
        self.conn.execute("DELETE FROM notes WHERE project = ?1", [project])?;
        Ok(())
    }

    pub fn forget_links(&self, project: &str) -> Result<()> {
        self.conn.execute("DELETE FROM links WHERE project = ?1", [project])?;
        self.conn.execute("DELETE FROM sessions WHERE project = ?1", [project])?;
        Ok(())
    }

    // --- chat --------------------------------------------------------------

    pub fn last_seq(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT coalesce(max(seq), 0) FROM messages", [], |r| r.get(0))?)
    }

    /// Returns false if the message was already known.
    pub fn add_message(&self, m: &Message) -> Result<bool> {
        let n = self
            .conn
            .prepare_cached("INSERT OR IGNORE INTO messages(seq, conv, data) VALUES (?1, ?2, ?3)")?
            .execute(params![m.seq, m.conv, serde_json::to_string(m)?])?;
        if n == 1 && m.seq % 200 == 0 {
            self.conn.execute(
                "DELETE FROM messages WHERE seq <= (SELECT seq FROM messages ORDER BY seq DESC LIMIT 1 OFFSET ?1)",
                [KEEP_MESSAGES],
            )?;
        }
        Ok(n == 1)
    }

    pub fn messages_after(&self, seq: i64) -> Result<Vec<Message>> {
        let mut stmt = self.conn.prepare_cached("SELECT data FROM messages WHERE seq > ?1 ORDER BY seq")?;
        let rows = stmt.query_map([seq], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }

    pub fn chats(&self) -> Result<Vec<Message>> {
        let sql =
            "SELECT data FROM messages WHERE seq IN (SELECT max(seq) FROM messages GROUP BY conv) ORDER BY seq DESC";
        let mut stmt = self.conn.prepare_cached(sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }

    pub fn history(&self, conv: &str, limit: u32) -> Result<Vec<Message>> {
        let sql =
            "SELECT data FROM (SELECT seq, data FROM messages WHERE conv = ?1 ORDER BY seq DESC LIMIT ?2) ORDER BY seq";
        let mut stmt = self.conn.prepare_cached(sql)?;
        let rows = stmt.query_map(params![conv, limit], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }

    pub fn queue(&self, req: &Req) -> Result<()> {
        self.conn.execute("INSERT INTO outbox(data) VALUES (?1)", [serde_json::to_string(req)?])?;
        Ok(())
    }

    pub fn queued(&self) -> Result<Vec<(i64, Req)>> {
        let mut stmt = self.conn.prepare_cached("SELECT n, data FROM outbox ORDER BY n")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        rows.map(|r| r.map_err(Into::into).and_then(|(n, d)| Ok((n, serde_json::from_str(&d)?)))).collect()
    }

    pub fn unqueue(&self, n: i64) -> Result<()> {
        self.conn.execute("DELETE FROM outbox WHERE n = ?1", [n])?;
        Ok(())
    }

    // --- sessions ----------------------------------------------------------

    /// Handle, project and read position of a known session.
    pub fn session(&self, key: &str) -> Result<Option<(String, String, i64)>> {
        Ok(self
            .conn
            .query_row("SELECT handle, project, cursor FROM sessions WHERE key = ?1", [key], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?)
    }

    pub fn set_session(&self, key: &str, handle: &str, project: &str, cursor: i64) -> Result<()> {
        // A handle moves on to a new session after a day of silence.
        self.conn.execute("DELETE FROM sessions WHERE handle = ?1 AND key != ?2", [handle, key])?;
        self.conn.execute(
            "INSERT INTO sessions(key, handle, project, cursor, used) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(key) DO UPDATE SET handle = ?2, project = ?3, cursor = ?4, used = ?5",
            params![key, handle, project, cursor, now_ms()],
        )?;
        self.conn.execute("DELETE FROM sessions WHERE used < ?1", [now_ms() - 30 * 24 * 3_600_000])?;
        Ok(())
    }

    /// The agent behind a session that is open right now, or `None` when it ends.
    pub fn set_agent(&self, key: &str, agent: Option<&str>) -> Result<()> {
        self.conn.execute("UPDATE sessions SET agent = ?2 WHERE key = ?1", params![key, agent])?;
        Ok(())
    }

    /// The agents of all sessions that were open when the service ended.
    pub fn agents(&self) -> Result<Vec<String>> {
        let mut query = self.conn.prepare("SELECT agent FROM sessions WHERE agent IS NOT NULL ORDER BY used")?;
        let rows = query.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn link(&self, root: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT project FROM links WHERE root = ?1", [root], |r| r.get(0)).optional()?)
    }

    /// All connected folders, each with its project.
    pub fn links(&self) -> Result<Vec<(String, String)>> {
        let mut query = self.conn.prepare("SELECT root, project FROM links ORDER BY root")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_link(&self, root: &str, project: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO links(root, project) VALUES (?1, ?2)", [root, project])?;
        Ok(())
    }
}
