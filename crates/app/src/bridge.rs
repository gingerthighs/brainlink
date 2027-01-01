//! Answers what the page asks. The page can do nothing else on this PC than
//! what is listed here.

use crate::link;
use brainlink_proto::ipc::{Client, LocalReq, LocalRes, Status};
use brainlink_proto::rules;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What goes to the page, or to the window around it.
pub enum Say {
    Answer(u64, Value),
    Event(Value),
    /// The page is ready and has dark or light colours.
    Dark(bool),
    /// Let the user choose a folder and answer with it.
    Pick(u64),
    /// What the title bar of the page does: "drag", "minimize", "maximize" or
    /// an edge to pull, such as "n" or "se".
    Window(String),
    /// Use the title bar of the page (true) or that of the system.
    Frame(bool),
    Close,
}

type Out = Arc<dyn Fn(Say) + Send + Sync>;
type Job = Box<dyn FnOnce(&mut Option<Client>) -> Result<Value, String> + Send>;

pub struct Bridge {
    jobs: Sender<(u64, Job)>,
    out: Out,
}

impl Bridge {
    pub fn new(out: Out) -> Self {
        let (jobs, todo) = channel::<(u64, Job)>();
        let todo = Arc::new(Mutex::new(todo));
        // A few at once, so that a slow answer does not hold up the others.
        for _ in 0..3 {
            let (todo, out) = (todo.clone(), out.clone());
            std::thread::spawn(move || work(&todo, &out));
        }
        let live = out.clone();
        std::thread::spawn(move || watch(&live));
        Self { jobs, out }
    }

    /// Takes a request of the page, and never blocks.
    pub fn ask(&self, text: &str) {
        let Ok(req) = serde_json::from_str::<Value>(text) else { return };
        let id = req["id"].as_u64().unwrap_or_default();
        let word = |name: &str| req[name].as_str().map(String::from);
        let (project, path) = (word("project"), word("path"));
        match req["op"].as_str().unwrap_or_default() {
            "status" | "join" | "remote" | "chats" | "history" | "link" => {
                self.job(id, move |client| {
                    let req: LocalReq = serde_json::from_value(req).map_err(|e| e.to_string())?;
                    Ok(match link::call(client, &req)? {
                        LocalRes::Remote { res } => serde_json::to_value(res),
                        res => serde_json::to_value(res),
                    }
                    .unwrap_or_default())
                });
            }
            "note_read" => self.job(id, move |client| {
                let file = note(&link::status(client)?, project, path)?;
                let changed = file.metadata().and_then(|m| m.modified()).ok();
                let updated = changed.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
                let content = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
                Ok(json!({"type": "note", "content": brainlink_proto::normalize(&content), "by": "", "updated": updated.as_millis() as u64}))
            }),
            // Notes are plain files in the vault. The service syncs them, like
            // after a change in any other editor.
            "note_write" => self.job(id, move |client| {
                let file = note(&link::status(client)?, project, path)?;
                let content = req["content"].as_str().ok_or("text is missing")?;
                let saved = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, content));
                saved.map_err(|e| format!("Nicht gespeichert: {e}"))?;
                Ok(ok())
            }),
            "note_delete" => self.job(id, move |client| {
                std::fs::remove_file(note(&link::status(client)?, project, path)?).map_err(|e| e.to_string())?;
                Ok(ok())
            }),
            "open" => self.job(id, move |client| {
                let status = link::status(client)?;
                link::show(&match (&project, &path) {
                    (_, Some(_)) => note(&status, project, path)?,
                    (Some(id), None) => folder(&status, id)?,
                    _ => status.vault,
                });
                Ok(ok())
            }),
            "agents" => self.slow(id, || {
                let list = link::run(&["setup", "--list"])?;
                let agents = list.lines().filter_map(|l| l.split_once(' ')).map(|(id, state)| {
                    json!({"id": id, "found": state != "missing", "connected": state == "connected"})
                });
                Ok(json!({"type": "agents", "agents": agents.collect::<Vec<_>>()}))
            }),
            "setup" => {
                let (agent, remove) = (word("agent"), req["remove"] == true);
                self.slow(id, move || {
                    let mut args = vec!["setup"];
                    args.extend(agent.as_deref().filter(|a| rules::check_id(a).is_ok()));
                    args.extend(remove.then_some("--remove"));
                    link::run(&args).map(|text| json!({"type": "text", "text": text}))
                });
            }
            "update_check" => self.slow(id, || {
                // Tests must not depend on what has been released.
                if std::env::var_os("BRAINLINK_NO_UPDATE_CHECK").is_some() {
                    return Ok(json!({"type": "text", "text": ""}));
                }
                link::run(&["update", "--check"]).map(|text| json!({"type": "text", "text": text}))
            }),
            "update" => {
                let out = self.out.clone();
                self.slow(id, move || {
                    link::run(&["update"])?;
                    if !cfg!(windows) {
                        link::restart("");
                    }
                    out(Say::Close);
                    Ok(ok())
                });
            }
            "theme" => {
                (self.out)(Say::Dark(req["dark"] == true));
                (self.out)(Say::Answer(id, ok()));
            }
            "pick_folder" => (self.out)(Say::Pick(id)),
            "window" => {
                (self.out)(match word("act").unwrap_or_default() {
                    act if act == "close" => Say::Close,
                    act => Say::Window(act),
                });
                (self.out)(Say::Answer(id, ok()));
            }
            "frame" => {
                (self.out)(Say::Answer(id, ok()));
                (self.out)(Say::Frame(req["own"] == true));
            }
            _ => (self.out)(Say::Answer(id, problem("unknown request"))),
        }
    }

    fn job(&self, id: u64, run: impl FnOnce(&mut Option<Client>) -> Result<Value, String> + Send + 'static) {
        let _ = self.jobs.send((id, Box::new(run)));
    }

    /// For programs that may run for minutes.
    fn slow(&self, id: u64, run: impl FnOnce() -> Result<Value, String> + Send + 'static) {
        let out = self.out.clone();
        std::thread::spawn(move || out(Say::Answer(id, run().unwrap_or_else(|e| problem(&e)))));
    }
}

fn ok() -> Value {
    json!({"type": "ok"})
}

fn problem(message: &str) -> Value {
    json!({"type": "error", "message": message})
}

pub fn picked(path: Option<PathBuf>) -> Value {
    json!({"type": "folder", "path": path})
}

fn work(todo: &Mutex<Receiver<(u64, Job)>>, out: &Out) {
    let mut client = None;
    loop {
        let next = todo.lock().unwrap_or_else(|e| e.into_inner()).recv();
        let Ok((id, job)) = next else { return };
        out(Say::Answer(id, job(&mut client).unwrap_or_else(|e| problem(&e))));
    }
}

/// Passes on everything that happens on the server.
fn watch(out: &Out) {
    loop {
        if let Ok(mut client) = Client::connect()
            && client.send(&LocalReq::Watch).is_ok()
        {
            while let Ok(res) = client.recv() {
                out(Say::Event(serde_json::to_value(res).unwrap_or_default()));
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn folder(status: &Status, project: &str) -> Result<PathBuf, String> {
    if !status.projects.iter().any(|p| p.id == project) {
        return Err("Dieses Projekt gibt es hier nicht.".into());
    }
    rules::check_id(project)?;
    Ok(status.vault.join(project))
}

fn note(status: &Status, project: Option<String>, path: Option<String>) -> Result<PathBuf, String> {
    let path = path.unwrap_or_default();
    rules::check_path(&path)?;
    Ok(folder(status, &project.unwrap_or_default())?.join(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_gets_no_further_than_the_notes_of_its_projects() {
        let project =
            serde_json::from_value(json!({"id": "app", "name": "App", "keys": [], "members": [], "access": "write"}));
        let status = Status { vault: "vault".into(), projects: vec![project.unwrap()], ..Default::default() };
        let try_note = |project: &str, path: &str| note(&status, Some(project.into()), Some(path.into()));
        assert_eq!(try_note("app", "a/b.md").unwrap(), PathBuf::from("vault").join("app").join("a/b.md"));
        for path in ["../x.md", "a/../../x.md", "/x.md", "C:/x.md", "a\\x.md", "x.exe", ".hidden/x.md", ""] {
            assert!(try_note("app", path).is_err(), "{path}");
        }
        assert!(try_note("other", "a.md").is_err() && try_note("..", "a.md").is_err());
    }

    #[test]
    fn requests_that_would_harm_are_unknown() {
        let (said, answers) = channel();
        let said = Mutex::new(said);
        let bridge = Bridge {
            jobs: channel().0,
            out: Arc::new(move |say| {
                if let Say::Answer(_, value) = say {
                    said.lock().unwrap().send(value).unwrap();
                }
            }),
        };
        for op in ["shutdown", "tool", "run", ""] {
            bridge.ask(&json!({"id": 1, "op": op}).to_string());
            assert_eq!(answers.recv().unwrap()["type"], "error", "{op}");
        }
        bridge.ask("no json");
        assert!(answers.try_recv().is_err());
    }
}
