//! Reads the few facts we need straight from `.git`, without starting Git.

use brainlink_proto::{GitRef, rules};
use std::path::{Path, PathBuf};

pub struct Repo {
    pub root: PathBuf,
    /// Folder with `HEAD`. Differs from `common` in a linked worktree.
    dir: PathBuf,
    common: PathBuf,
}

impl Repo {
    pub fn find(cwd: &Path) -> Option<Repo> {
        let root = cwd.ancestors().find(|d| d.join(".git").exists())?.to_path_buf();
        let dot = root.join(".git");
        let dir = if dot.is_dir() {
            dot
        } else {
            let text = std::fs::read_to_string(&dot).ok()?;
            root.join(text.strip_prefix("gitdir:")?.trim())
        };
        let common = match std::fs::read_to_string(dir.join("commondir")) {
            Ok(rel) => dir.join(rel.trim()),
            Err(_) => dir.clone(),
        };
        Some(Repo { root, dir, common })
    }

    pub fn position(&self) -> GitRef {
        let Ok(head) = std::fs::read_to_string(self.dir.join("HEAD")) else { return GitRef::default() };
        let head = head.trim();
        let Some(name) = head.strip_prefix("ref:").map(str::trim) else {
            return GitRef { branch: None, commit: Some(head.to_string()) };
        };
        let commit = std::fs::read_to_string(self.common.join(name)).ok().map(|s| s.trim().to_string()).or_else(|| {
            let packed = std::fs::read_to_string(self.common.join("packed-refs")).ok()?;
            packed.lines().find_map(|l| l.strip_suffix(name)?.strip_suffix(' ').map(str::to_string))
        });
        GitRef { branch: Some(name.strip_prefix("refs/heads/").unwrap_or(name).to_string()), commit }
    }

    /// Identities that are the same on every PC: all remotes, or the first
    /// commit if the repository has no remote yet.
    pub fn keys(&self) -> Vec<String> {
        let config = std::fs::read_to_string(self.common.join("config")).unwrap_or_default();
        let mut keys = remotes(&config);
        if keys.is_empty() {
            let mut cmd = std::process::Command::new("git");
            cmd.arg("-C").arg(&self.root).args(["rev-list", "--max-parents=0", "HEAD"]);
            crate::sys::hide_window(&mut cmd);
            if let Ok(out) = cmd.output() {
                let text = String::from_utf8_lossy(&out.stdout);
                keys.extend(text.lines().rfind(|l| l.len() >= 40).map(|l| format!("root:{l}")));
            }
        }
        keys
    }
}

fn remotes(config: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut in_remote = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_remote = line.starts_with("[remote ");
        } else if let Some((name, value)) = line.split_once('=').filter(|_| in_remote)
            && name.trim() == "url"
                && let Some(key) = rules::remote_key(value).filter(|k| !keys.contains(k)) {
                    keys.push(key);
                }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_config_and_head() {
        let dir = tempfile::tempdir().unwrap();
        let git = dir.path().join(".git");
        std::fs::create_dir_all(git.join("refs/heads/fix")).unwrap();
        std::fs::create_dir_all(dir.path().join("src/deep")).unwrap();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/fix/ui\n").unwrap();
        std::fs::write(git.join("packed-refs"), "# pack\nabcdef0123 refs/heads/fix/ui\n").unwrap();
        let config = "[core]\n\turl = x\n[remote \"origin\"]\n\turl = git@github.com:Anna/App.git\n\tfetch = +refs\n";
        std::fs::write(git.join("config"), config).unwrap();
        let repo = Repo::find(&dir.path().join("src/deep")).unwrap();
        assert_eq!(repo.root, dir.path());
        assert_eq!(repo.keys(), ["remote:github.com/anna/app"]);
        assert_eq!(repo.position().label(), "fix/ui@abcdef01");
        std::fs::write(git.join("refs/heads/fix/ui"), "1234567890\n").unwrap();
        assert_eq!(repo.position().commit.as_deref(), Some("1234567890"));
    }
}
