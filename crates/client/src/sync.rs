//! Keeps the vault folder and the server the same.
//!
//! The server only accepts a note that is based on its current revision. All
//! merging happens here, with the last agreed text as the common base.

use crate::secrets;
use crate::service::Service;
use crate::store::Base;
use anyhow::{Context, Result, bail};
use brainlink_proto::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Lies in every project folder. If it is missing, the folder was moved or the
/// drive is not there: then notes are fetched again instead of deleted.
const MARKER: &str = ".brainlink";
/// More deletions than this at once look like an accident.
const MASS_DELETE: usize = 20;

pub fn merge(base: &str, mine: &str, theirs: &str) -> Option<String> {
    if mine == theirs || theirs == base {
        return Some(mine.to_string());
    }
    if mine == base {
        return Some(theirs.to_string());
    }
    diffy::merge(base, mine, theirs).ok()
}

/// Joins a checked note path to the project folder without following links.
fn locate(dir: &Path, path: &str) -> Result<PathBuf> {
    rules::check_path(path).map_err(|e| anyhow::anyhow!("{path}: {e}"))?;
    let mut full = dir.to_path_buf();
    for part in path.split('/') {
        full.push(part);
        if std::fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!("{path}: links inside the vault are not synced");
        }
    }
    Ok(full)
}

fn read(file: &Path) -> Result<Option<String>> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(Some(normalize(&String::from_utf8(bytes).context("not a UTF-8 text")?))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Replaces the file in one step, so editors never see half a note.
fn write(file: &Path, content: &str) -> Result<()> {
    let dir = file.parent().context("note without folder")?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".brainlink-{}.tmp", std::process::id()));
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

fn stamp(file: &Path) -> (i64, i64) {
    let Ok(meta) = std::fs::metadata(file) else { return (0, 0) };
    let time = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    (time.map_or(0, |d| d.as_nanos() as i64), meta.len() as i64)
}

/// All note files below `dir` with their stamps.
fn walk(dir: &Path, prefix: &str, out: &mut HashMap<String, (i64, i64)>, problems: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if name.starts_with('.') || kind.is_symlink() {
            continue;
        }
        let path = format!("{prefix}{name}");
        if kind.is_dir() {
            walk(&entry.path(), &format!("{path}/"), out, problems);
        } else if name.to_ascii_lowercase().ends_with(".md") {
            match rules::check_path(&path) {
                Ok(()) => drop(out.insert(path, stamp(&entry.path()))),
                Err(e) => problems.push(format!("{path}: {e}")),
            }
        }
    }
}

impl Service {
    pub fn project_dir(&self, project: &str) -> PathBuf {
        self.vault.join(project)
    }

    /// Compares everything with the server, then sends local changes.
    pub async fn sync_full(&self, project: &str) -> Result<()> {
        let _guard = self.sync_lock.lock().await;
        self.prepare(project)?;
        self.pull_changes(project).await?;
        self.push_changes(project).await
    }

    async fn pull_changes(&self, project: &str) -> Result<()> {
        let Res::Notes { notes } = self.ask(&Req::NoteList { project: project.into() }).await? else {
            bail!("unexpected answer");
        };
        let known: HashMap<String, i64> =
            self.store().bases(project)?.into_iter().map(|(path, rev, ..)| (path, rev)).collect();
        for meta in notes {
            if known.get(&meta.path).is_none_or(|rev| *rev < meta.rev) {
                let result = if meta.deleted && !known.contains_key(&meta.path) {
                    Ok(()) // Deleted before this PC ever saw it.
                } else {
                    self.pull(project, &meta.path).await
                };
                self.note_problem(project, &meta.path, result)?;
            }
        }
        Ok(())
    }

    /// Sends local changes only, unless the folder was lost.
    pub async fn sync_local(&self, project: &str) -> Result<()> {
        let _guard = self.sync_lock.lock().await;
        if self.prepare(project)? {
            self.pull_changes(project).await?;
        }
        self.push_changes(project).await
    }

    pub async fn sync_remote(&self, project: &str, path: &str, rev: i64) -> Result<()> {
        let _guard = self.sync_lock.lock().await;
        if self.store().base(project, path)?.is_some_and(|b| b.rev >= rev) {
            return Ok(());
        }
        if self.prepare(project)? {
            self.mark_dirty(project);
            self.pull_changes(project).await?;
        }
        let result = self.pull(project, path).await;
        self.note_problem(project, path, result)
    }

    /// Writes a note for an agent and sends it right away. Returns the
    /// revision, or `None` if the server is not reachable.
    pub async fn write_note(
        &self,
        project: &str,
        path: &str,
        edit: impl FnOnce(Option<String>) -> Result<String>,
        by: &str,
        git: GitRef,
    ) -> Result<Option<i64>> {
        let _guard = self.sync_lock.lock().await;
        if self.prepare(project)? && self.net.connected() {
            self.pull_changes(project).await?;
        }
        let file = locate(&self.project_dir(project), path)?;
        let content = normalize(&edit(read(&file)?)?);
        if content.len() > MAX_NOTE {
            bail!("note is larger than {} KiB", MAX_NOTE / 1024);
        }
        if let Some(found) = secrets::find(&content) {
            bail!("not saved: the text contains a credential ({found}). Describe where it is stored instead.");
        }
        write(&file, &content)?;
        self.authors.lock().unwrap().insert((project.into(), path.into()), (by.into(), git));
        if !self.net.connected() {
            return Ok(None);
        }
        self.push(project, path).await?;
        Ok(self.store().base(project, path)?.map(|b| b.rev))
    }

    pub fn read_note(&self, project: &str, path: &str) -> Result<Option<String>> {
        read(&locate(&self.project_dir(project), path)?)
    }

    /// The project was deleted, or this user was removed from it. The notes stay
    /// on this PC, but out of the way: a new project with the same name must
    /// not bring them back.
    pub async fn retire(&self, project: &str) -> Result<Option<PathBuf>> {
        let _guard = self.sync_lock.lock().await;
        self.store().forget_project(project)?;
        self.store().forget_links(project)?;
        let dir = self.project_dir(project);
        if !dir.join(MARKER).exists() {
            return Ok(None);
        }
        let old = self.vault.join(".removed");
        std::fs::create_dir_all(&old)?;
        let target = old.join(format!("{project}-{}", now_ms() / 1000));
        std::fs::remove_file(dir.join(MARKER))?;
        std::fs::rename(&dir, &target)?;
        Ok(Some(target))
    }

    /// Returns true if the folder is new and has to be filled first.
    fn prepare(&self, project: &str) -> Result<bool> {
        rules::check_id(project).map_err(anyhow::Error::msg)?;
        // A late file event must not bring back the folder of a removed project.
        if !self.project_ids().iter().any(|p| p == project) {
            bail!("project '{project}' is not on the server");
        }
        let dir = self.project_dir(project);
        let marker = dir.join(MARKER);
        if !marker.exists() {
            self.store().forget_project(project)?;
            std::fs::create_dir_all(&dir)?;
            std::fs::write(marker, "This folder is synced by BrainLink.\n")?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Problems with one file must not stop the others. Losing the connection
    /// does stop the run: it starts again after the reconnect.
    fn note_problem(&self, project: &str, path: &str, result: Result<()>) -> Result<()> {
        let key = format!("{project}/{path}");
        match result {
            Ok(()) => self.warn(&key, None),
            Err(e) if !self.net.connected() => return Err(e),
            Err(e) => self.warn(&key, Some(format!("{key}: {e:#}"))),
        }
        Ok(())
    }

    async fn push_changes(&self, project: &str) -> Result<()> {
        let dir = self.project_dir(project);
        let (mut files, mut problems) = (HashMap::new(), Vec::new());
        walk(&dir, "", &mut files, &mut problems);
        let list = (!problems.is_empty()).then(|| format!("{project}: not synced: {}", problems.join("; ")));
        self.warn(&format!("{project}#names"), list);

        let bases = self.store().bases(project)?;
        let alive = bases.iter().filter(|b| !b.2).count();
        let missing: HashSet<&str> = bases
            .iter()
            .filter(|(path, _, deleted, _)| !deleted && !files.contains_key(path))
            .map(|b| b.0.as_str())
            .collect();
        let mass = missing.len() > MASS_DELETE && missing.len() * 2 > alive;
        self.warn(
            &format!("{project}#mass"),
            mass.then(|| format!("{project}: {} notes vanished at once, so they were restored", missing.len())),
        );
        // Deletions first: a rename that only changes case needs that order.
        for path in &missing {
            let result = if mass { self.restore(project, path) } else { self.push(project, path).await };
            self.note_problem(project, path, result)?;
        }
        let stamps: HashMap<&str, (i64, i64)> = bases.iter().map(|b| (b.0.as_str(), b.3)).collect();
        for (path, now) in &files {
            if stamps.get(path.as_str()) != Some(now) {
                let result = self.push(project, path).await;
                self.note_problem(project, path, result)?;
            }
        }
        Ok(())
    }

    fn restore(&self, project: &str, path: &str) -> Result<()> {
        let Some(base) = self.store().base(project, path)? else { return Ok(()) };
        let file = locate(&self.project_dir(project), path)?;
        write(&file, &base.content)?;
        self.store().set_stamp(project, path, stamp(&file))
    }

    /// Sends one note as it is on disk.
    async fn push(&self, project: &str, path: &str) -> Result<()> {
        let file = locate(&self.project_dir(project), path)?;
        for _ in 0..5 {
            let base = self.store().base(project, path)?.unwrap_or_default();
            let seen = stamp(&file);
            let author = self.authors.lock().unwrap().get(&(project.to_string(), path.to_string())).cloned();
            let (by, git) = author.unwrap_or_else(|| (self.user(), GitRef::default()));
            let (project_s, path_s) = (project.to_string(), path.to_string());
            let (req, content) = match read(&file)? {
                Some(content) => {
                    if !base.deleted && base.rev > 0 && hash(&content) == base.hash {
                        return self.store().set_stamp(project, path, seen);
                    }
                    if content.len() > MAX_NOTE {
                        bail!("larger than {} KiB", MAX_NOTE / 1024);
                    }
                    if let Some(found) = secrets::find(&content) {
                        bail!("not synced, it contains a credential ({found})");
                    }
                    let req = Req::NotePut {
                        project: project_s,
                        path: path_s,
                        base_rev: base.rev,
                        content: content.clone(),
                        by,
                        git,
                    };
                    (req, Some(content))
                }
                None if base.rev == 0 || base.deleted => return Ok(()),
                None => (Req::NoteDelete { project: project_s, path: path_s, base_rev: base.rev, by }, None),
            };
            match self.ask(&req).await? {
                Res::Saved { rev } => {
                    self.authors.lock().unwrap().remove(&(project.to_string(), path.to_string()));
                    let deleted = content.is_none();
                    let content = content.unwrap_or_default();
                    let base = Base { rev, hash: hash(&content), deleted, content, stamp: seen };
                    return self.store().set_base(project, path, &base);
                }
                Res::Stale { current } => self.apply(project, current)?,
                _ => bail!("unexpected answer"),
            }
        }
        bail!("changes too quickly, trying again later")
    }

    async fn pull(&self, project: &str, path: &str) -> Result<()> {
        let req = Req::NoteGet { project: project.into(), path: path.into(), rev: None };
        let Res::Note(note) = self.ask(&req).await? else { bail!("unexpected answer") };
        self.apply(project, note)
    }

    /// Brings a note from the server to disk. Local edits that are not sent yet
    /// are merged in. They then differ from the new base and get pushed.
    fn apply(&self, project: &str, note: Note) -> Result<()> {
        let path = note.meta.path.as_str();
        let file = locate(&self.project_dir(project), path)?;
        let old = self.store().base(project, path)?.unwrap_or_default();
        let disk = read(&file)?;
        let edited = match &disk {
            Some(text) => old.rev == 0 || old.deleted || hash(text) != old.hash,
            None => false,
        };
        let mut base = Base {
            rev: note.meta.rev,
            hash: hash(&note.content),
            deleted: note.meta.deleted,
            content: note.content,
            stamp: (0, 0),
        };
        match disk {
            Some(text) if edited && !base.deleted => match merge(&old.content, &text, &base.content) {
                Some(merged) => {
                    if merged != text {
                        write(&file, &merged)?;
                    }
                    if merged == base.content {
                        base.stamp = stamp(&file);
                    }
                }
                None => {
                    let copy = self.conflict_path(project, path)?;
                    write(&locate(&self.project_dir(project), &copy)?, &text)?;
                    write(&file, &base.content)?;
                    base.stamp = stamp(&file);
                    self.warn(
                        &format!("{project}/{path}#conflict"),
                        Some(format!("{project}/{path}: changed in two places, your version is in '{copy}'")),
                    );
                    self.mark_dirty(project);
                }
            },
            // Edited here, deleted there: the edit wins and is pushed again.
            Some(_) if edited => self.mark_dirty(project),
            Some(_) if base.deleted => std::fs::remove_file(&file)?,
            None if base.deleted => {}
            _ => {
                write(&file, &base.content)?;
                base.stamp = stamp(&file);
            }
        }
        if base.stamp == (0, 0) && !base.deleted {
            self.mark_dirty(project);
        }
        self.store().set_base(project, path, &base)
    }

    fn conflict_path(&self, project: &str, path: &str) -> Result<String> {
        let stem = &path[..path.len() - 3];
        for n in 1..1000 {
            let copy = format!("{stem} (conflict {} {n}).md", self.user());
            if !locate(&self.project_dir(project), &copy)?.exists() {
                return Ok(copy);
            }
        }
        bail!("too many conflict copies")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_separate_edits_and_reports_real_conflicts() {
        let base = "a\nb\nc\nd\ne\n";
        assert_eq!(merge(base, "A\nb\nc\nd\ne\n", "a\nb\nc\nd\nE\n").as_deref(), Some("A\nb\nc\nd\nE\n"));
        assert_eq!(merge(base, base, "x\n").as_deref(), Some("x\n"));
        assert_eq!(merge(base, "x\n", base).as_deref(), Some("x\n"));
        assert_eq!(merge(base, "a\nb\nX\nd\ne\n", "a\nb\nY\nd\ne\n"), None);
    }

    #[test]
    fn never_leaves_the_project_folder() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../x.md", "a/../../x.md", "C:/x.md", "x.txt"] {
            assert!(locate(dir.path(), bad).is_err(), "{bad}");
        }
        assert!(locate(dir.path(), "a/b.md").is_ok());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp", dir.path().join("out")).unwrap();
            assert!(locate(dir.path(), "out/x.md").is_err());
        }
    }
}
