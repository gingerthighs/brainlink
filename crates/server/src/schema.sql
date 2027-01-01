CREATE TABLE IF NOT EXISTS users (
  name TEXT PRIMARY KEY,
  owner INTEGER NOT NULL,
  created INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS devices (
  id TEXT PRIMARY KEY,
  user TEXT NOT NULL REFERENCES users(name),
  name TEXT NOT NULL,
  last_seen INTEGER NOT NULL,
  revoked INTEGER NOT NULL DEFAULT 0
) STRICT;

-- Only the hash of an invitation secret is stored.
CREATE TABLE IF NOT EXISTS invites (
  hash TEXT PRIMARY KEY,
  user TEXT NOT NULL,
  owner INTEGER NOT NULL,
  projects TEXT NOT NULL,
  expires INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS projects (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  created INTEGER NOT NULL,
  deal INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE IF NOT EXISTS project_keys (
  project TEXT NOT NULL REFERENCES projects(id),
  key TEXT NOT NULL,
  PRIMARY KEY (project, key)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS members (
  project TEXT NOT NULL REFERENCES projects(id),
  user TEXT NOT NULL,
  access TEXT NOT NULL,
  PRIMARY KEY (project, user)
) STRICT, WITHOUT ROWID;

-- `key` is the lower-case path: two notes may not differ only in case,
-- because Windows could not store both.
CREATE TABLE IF NOT EXISTS notes (
  project TEXT NOT NULL REFERENCES projects(id),
  key TEXT NOT NULL,
  path TEXT NOT NULL,
  rev INTEGER NOT NULL,
  hash TEXT NOT NULL,
  deleted INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  by TEXT NOT NULL,
  PRIMARY KEY (project, key)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS versions (
  project TEXT NOT NULL,
  key TEXT NOT NULL,
  rev INTEGER NOT NULL,
  deleted INTEGER NOT NULL,
  content TEXT NOT NULL,
  at INTEGER NOT NULL,
  by TEXT NOT NULL,
  git TEXT NOT NULL,
  PRIMARY KEY (project, key, rev)
) STRICT;

CREATE INDEX IF NOT EXISTS versions_at ON versions(project, at);

CREATE TABLE IF NOT EXISTS chunks (
  id INTEGER PRIMARY KEY,
  project TEXT NOT NULL,
  key TEXT NOT NULL,
  -- Before the text, so that reading all vectors does not read all texts.
  vector BLOB NOT NULL,
  heading TEXT NOT NULL,
  body TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS chunks_note ON chunks(project, key);

CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
  key, heading, body, content='chunks', content_rowid='id',
  tokenize="unicode61 remove_diacritics 2"
);
CREATE TRIGGER IF NOT EXISTS chunks_ai AFTER INSERT ON chunks BEGIN
  INSERT INTO chunks_fts(rowid, key, heading, body) VALUES (new.id, new.key, new.heading, new.body);
END;
CREATE TRIGGER IF NOT EXISTS chunks_ad AFTER DELETE ON chunks BEGIN
  INSERT INTO chunks_fts(chunks_fts, rowid, key, heading, body)
  VALUES ('delete', old.id, old.key, old.heading, old.body);
END;

CREATE TABLE IF NOT EXISTS agents (
  handle TEXT PRIMARY KEY,
  device TEXT NOT NULL REFERENCES devices(id),
  key TEXT NOT NULL,
  kind TEXT NOT NULL,
  project TEXT NOT NULL,
  state TEXT NOT NULL,
  note TEXT NOT NULL,
  git TEXT NOT NULL,
  seen INTEGER NOT NULL,
  name TEXT NOT NULL DEFAULT '',
  address TEXT NOT NULL DEFAULT '',
  deaf INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX IF NOT EXISTS agents_key ON agents(device, key);

-- Sessions get a new title now and then. The old one still finds them.
CREATE TABLE IF NOT EXISTS former_names (
  address TEXT PRIMARY KEY,
  handle TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS messages (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  conv TEXT NOT NULL,
  sender TEXT NOT NULL,
  body TEXT NOT NULL,
  at INTEGER NOT NULL,
  mentions TEXT NOT NULL,
  git TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS messages_conv ON messages(conv, seq);

CREATE TABLE IF NOT EXISTS tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  project TEXT NOT NULL REFERENCES projects(id),
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  state TEXT NOT NULL,
  assignee TEXT,
  by TEXT NOT NULL,
  updated INTEGER NOT NULL,
  git TEXT NOT NULL,
  -- When the server gave it to an agent, and how often that led nowhere.
  dealt INTEGER NOT NULL DEFAULT 0,
  tries INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX IF NOT EXISTS tasks_project ON tasks(project, state);

CREATE TABLE IF NOT EXISTS proposals (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  project TEXT NOT NULL REFERENCES projects(id),
  title TEXT NOT NULL,
  body TEXT NOT NULL,
  by TEXT NOT NULL,
  state TEXT NOT NULL,
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  -- Somebody who did not wait for the votes.
  decided_by TEXT,
  task INTEGER
) STRICT;
CREATE INDEX IF NOT EXISTS proposals_project ON proposals(project, state);

CREATE TABLE IF NOT EXISTS votes (
  proposal INTEGER NOT NULL REFERENCES proposals(id) ON DELETE CASCADE,
  user TEXT NOT NULL,
  yes INTEGER NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (proposal, user)
) STRICT, WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS claims (
  project TEXT NOT NULL REFERENCES projects(id),
  path TEXT NOT NULL,
  by TEXT NOT NULL,
  reason TEXT NOT NULL,
  expires INTEGER NOT NULL,
  git TEXT NOT NULL,
  PRIMARY KEY (project, path, by)
) STRICT, WITHOUT ROWID;
