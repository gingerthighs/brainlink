//! Operates the window like a person would, against a real server and service.
//! Needs the other programs: `cargo build --workspace` first.

use crate::App;
use eframe::egui::{Key, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Running(Vec<Child>);

impl Drop for Running {
    fn drop(&mut self) {
        // The window is closed by now. A request it still had open would start
        // a new service if the old one was gone already.
        std::thread::sleep(Duration::from_millis(300));
        for child in &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn program(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap();
    exe.ancestors().map(|d| d.join(&file)).find(|p| p.is_file()).expect("run `cargo build --workspace` first")
}

fn run(name: &str, args: &[&str], dir: &Path) -> String {
    let out = Command::new(program(name)).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "{name} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn until(h: &mut Harness<App>, what: &str, mut check: impl FnMut(&Harness<App>) -> bool) {
    let start = Instant::now();
    loop {
        h.step();
        if check(h) {
            // Every field and button in every view needs a name for screen readers.
            h.check_accessibility();
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Text fields have no label, so they are found by their position in the view.
fn type_into(h: &mut Harness<App>, field: usize, text: &str) {
    let fields = By::new().predicate(|n| matches!(n.role(), Role::TextInput | Role::MultilineTextInput));
    h.query_all(fields).nth(field).expect("text field").focus();
    h.step();
    h.event(eframe::egui::Event::Text(text.into()));
    h.step();
}

#[test]
fn a_person_can_join_chat_write_notes_and_invite() {
    let dir = tempfile::tempdir().unwrap();
    let (data, home, vault) = (dir.path().join("server"), dir.path().join("home"), dir.path().join("vault"));
    let port = std::net::UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port();
    // SAFETY: this is the only test in the program, and no thread runs yet
    // that could read the environment.
    unsafe {
        for (name, value) in [("BRAINLINK_DATA", &data), ("BRAINLINK_HOME", &home), ("BRAINLINK_VAULT", &vault)] {
            std::env::set_var(name, value);
        }
        std::env::set_var("BRAINLINK_RELAY", "off");
        std::env::set_var("BRAINLINK_WEB", "off");
        std::env::set_var("BRAINLINK_NO_UPDATE_CHECK", "1");
        std::env::set_var("BRAINLINK_PORT", port.to_string());
    }
    let quiet = |name: &str, args: &[&str]| {
        Command::new(program(name)).args(args).stdout(Stdio::null()).current_dir(dir.path()).spawn().unwrap()
    };
    let mut running = Running(vec![quiet("brainlink-server", &[])]);
    while !data.join("alive").exists() {
        std::thread::sleep(Duration::from_millis(20));
    }
    running.0.push(quiet("brainlink", &["service"]));
    let code = run("brainlink-server", &["invite", "--owner", "anna"], dir.path());

    let mut h = Harness::builder().with_size([1120.0, 720.0]).build_eframe(|cc| App::new(&cc.egui_ctx));
    until(&mut h, "welcome page", |h| h.query_by_label("Verbinden").is_some());
    type_into(&mut h, 0, &code);
    h.get_by_label("Verbinden").click();
    until(&mut h, "joined", |h| h.query_by_label("Noch kein Projekt").is_some());

    h.get_by_label("Einstellungen").click();
    until(&mut h, "settings", |h| h.query_by_label("Einladung erstellen").is_some());
    type_into(&mut h, 0, "Mein Spiel");
    h.get_by_label("Anlegen").click();
    until(&mut h, "project", |h| h.state().project == "mein-spiel");
    type_into(&mut h, 1, "Ben");
    h.get_by_label("Einladung erstellen").click();
    until(&mut h, "invitation", |h| h.state().settings.code.as_ref().is_some_and(|c| c.starts_with("brain1")));

    h.get_by_label_contains("Chat").click();
    until(&mut h, "chat", |h| h.query_by_label("Senden").is_some());
    // So far every label had to exist in our own fonts. People may write more,
    // which the real window draws with the fonts of the system.
    h.ctx.set_missing_glyph_policy(eframe::egui::epaint::text::MissingGlyphPolicy::Tofu);
    type_into(&mut h, 1, "Hallo zusammen ✅");
    h.key_press(Key::Enter);
    until(&mut h, "own message", |h| h.query_by_label("Hallo zusammen ✅").is_some());

    h.get_by_label("Notizen").click();
    until(&mut h, "notes", |h| h.query_by_label("Neu").is_some());
    h.ctx.set_missing_glyph_policy(eframe::egui::epaint::text::MissingGlyphPolicy::Panic);
    h.get_by_label("Neu").click();
    h.step();
    h.step();
    h.event(eframe::egui::Event::Text("ideen/level eins".into()));
    h.step();
    h.key_press(Key::Enter);
    until(&mut h, "new note", |h| h.query_by_label("ideen/level eins.md").is_some());
    let file = vault.join("mein-spiel").join("ideen").join("level eins.md");
    until(&mut h, "note on disk", |_| file.exists());
    // Somebody else changes the open note: the editor follows.
    std::fs::write(&file, "# Neu\nvon aussen\n").unwrap();
    until(&mut h, "change from outside", |h| h.query_by_value("# Neu\nvon aussen\n").is_some());
    h.get_by_label("Löschen").click();
    until(&mut h, "question", |h| h.query_by_label("Wirklich löschen").is_some());
    h.get_by_label("Wirklich löschen").click();
    until(&mut h, "deleted", |_| !file.exists());

    h.get_by_label("Aufgaben").click();
    until(&mut h, "tasks", |h| h.query_by_label("Anlegen").is_some());
    type_into(&mut h, 0, "Level bauen");
    h.get_by_label("Anlegen").click();
    until(&mut h, "task", |h| h.query_by_label("#1 Level bauen").is_some());
    h.get_by_label("#1 Level bauen").click();
    until(&mut h, "task details", |h| h.query_by_label("Erledigt").is_some());
    h.get_by_label("Erledigt").click();
    until(&mut h, "task done", |h| h.query_by_label("ERLEDIGT  1").is_some());
}
