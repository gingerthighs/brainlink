//! Notes are plain files in the vault. The app edits them like any other
//! editor would, and the service does the syncing.

use crate::link::{For, Link};
use crate::{clock, theme::*};
use brainlink_proto::ipc::Status;
use brainlink_proto::*;
use eframe::egui::{self, Key, Modifiers, Panel, RichText, ScrollArea, TextEdit, TextStyle, Ui};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Notes {
    dir: PathBuf,
    paths: Vec<String>,
    query: String,
    hits: Option<(String, Vec<Hit>)>,
    open: Option<Open>,
    new: Option<String>,
    pub versions: Option<(String, Vec<NoteMeta>)>,
    confirm_delete: bool,
}

struct Open {
    path: String,
    text: String,
    /// Content of the file when it was last read or written.
    disk: String,
    /// The file changed while there were unsaved edits.
    clash: bool,
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if name.starts_with('.') || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            walk(&entry.path(), &format!("{prefix}{name}/"), out);
        } else if name.to_ascii_lowercase().ends_with(".md") {
            out.push(format!("{prefix}{name}"));
        }
    }
}

impl Notes {
    pub fn scan(&mut self, status: Option<&Status>, project: &str) {
        let Some(status) = status else { return };
        self.dir = status.vault.join(project);
        self.paths.clear();
        walk(&self.dir, "", &mut self.paths);
        // Top level first, then folder by folder, regardless of case.
        self.paths.sort_by_key(|p| (p.contains('/'), p.to_lowercase()));
        if let Some(open) = &mut self.open {
            let now = normalize(&std::fs::read_to_string(self.dir.join(&open.path)).unwrap_or_default());
            if now != open.disk {
                if open.text == open.disk {
                    open.text = now.clone();
                } else {
                    open.clash = true;
                }
                open.disk = now;
            }
        }
    }

    pub fn set_hits(&mut self, query: String, hits: Vec<Hit>) {
        if query == self.query {
            self.hits = Some((query, hits));
        }
    }

    pub fn restore(&mut self, path: String, note: Note) {
        self.versions = None;
        if let Some(open) = self.open.as_mut().filter(|o| o.path == path) {
            open.text = note.content;
        }
    }

    fn load(&mut self, path: &str) {
        let text = normalize(&std::fs::read_to_string(self.dir.join(path)).unwrap_or_default());
        self.open = Some(Open { path: path.into(), disk: text.clone(), text, clash: false });
        self.versions = None;
        self.confirm_delete = false;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        link: &Link,
        status: Option<&Status>,
        project: &str,
        notice: &mut Option<(String, bool)>,
    ) {
        let side = egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 14, top: 0, bottom: 0 });
        Panel::left("notes").default_size(250.0).size_range(180.0..=420.0).frame(side).show(ui, |ui| {
            self.list(ui, link, status, project, notice);
        });
        let frame = egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 0, top: 0, bottom: 0 });
        egui::CentralPanel::default().frame(frame).show(ui, |ui| self.editor(ui, link, status, project, notice));
    }

    fn list(
        &mut self,
        ui: &mut Ui,
        link: &Link,
        status: Option<&Status>,
        project: &str,
        notice: &mut Option<(String, bool)>,
    ) {
        ui.horizontal(|ui| {
            if ui.button("Neu").clicked() {
                self.new = Some(String::new());
            }
            if ui.button("Ordner").on_hover_text("Im Dateimanager öffnen, zum Beispiel für Obsidian").clicked() {
                crate::link::open(&self.dir);
            }
        });
        if let Some(name) = &mut self.new {
            let response = ui.add(TextEdit::singleline(name).hint_text("ordner/name").desired_width(f32::INFINITY));
            response.request_focus();
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.new = None;
            } else if ui.input(|i| i.key_pressed(Key::Enter)) {
                let mut path = name.trim().replace('\\', "/");
                if !path.to_lowercase().ends_with(".md") {
                    path.push_str(".md");
                }
                match rules::check_path(&path) {
                    Err(e) => *notice = Some((format!("{path}: {e}"), true)),
                    Ok(()) => {
                        self.new = None;
                        if !self.dir.join(&path).exists() {
                            let title = path.rsplit('/').next().unwrap_or(&path).trim_end_matches(".md").to_string();
                            save(&self.dir, &path, &format!("# {title}\n\n"), notice);
                        }
                        self.scan(status, project);
                        self.load(&path);
                    }
                }
            }
        }
        let search = ui.add(TextEdit::singleline(&mut self.query).hint_text("Suchen").desired_width(f32::INFINITY));
        if search.changed() {
            self.hits = None;
            if self.query.trim().len() > 1 {
                let req = Req::Search { project: project.into(), query: self.query.clone(), limit: 20 };
                link.remote(For::Hits(self.query.clone()), req);
            }
        }
        ui.add_space(4.0);
        let mut chosen = None;
        let current = self.open.as_ref().map(|o| o.path.as_str()).unwrap_or("");
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if let Some((_, hits)) = &self.hits {
                if hits.is_empty() {
                    ui.label(weak("Nichts gefunden."));
                } else if hits[0].score < WEAK_SCORE {
                    ui.label(weak("Nichts passt genau. Ähnlich:"));
                }
                for hit in hits {
                    let text = RichText::new(format!("{} › {}", hit.path, hit.heading));
                    if ui.add(egui::Button::selectable(hit.path == current, text).truncate()).clicked() {
                        chosen = Some(hit.path.clone());
                    }
                    let start: String =
                        hit.snippet.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
                    ui.add(egui::Label::new(small(&start)).wrap());
                }
                return;
            }
            if self.paths.is_empty() {
                ui.label(weak("Noch keine Notizen."));
            }
            let mut folder = "";
            for path in &self.paths {
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                if dir != folder {
                    ui.add_space(6.0);
                    ui.label(small(dir));
                    folder = dir;
                }
                let button = egui::Button::selectable(path == current, name.trim_end_matches(".md")).truncate();
                if ui.add(button.min_size([ui.available_width(), 24.0].into())).clicked() {
                    chosen = Some(path.clone());
                }
            }
        });
        if let Some(path) = chosen {
            match self.open.as_ref().filter(|o| o.text != o.disk) {
                Some(o) => *notice = Some((format!("„{}“ hat ungespeicherte Änderungen (Strg+S).", o.path), true)),
                None => self.load(&path),
            }
        }
    }

    fn editor(
        &mut self,
        ui: &mut Ui,
        link: &Link,
        status: Option<&Status>,
        project: &str,
        notice: &mut Option<(String, bool)>,
    ) {
        let Some(open) = &mut self.open else {
            hint(ui, "Keine Notiz offen", "Links eine auswählen oder mit „Neu“ anlegen.");
            return;
        };
        let changed = open.text != open.disk;
        let (mut store, mut discard, mut delete) = (false, false, false);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&open.path).heading());
            if changed {
                store = primary(ui, "Speichern").clicked();
                discard = ui.button("Verwerfen").clicked();
            }
            if ui.button("Verlauf").clicked() {
                let req = Req::NoteHistory { project: project.into(), path: open.path.clone() };
                link.remote(For::Versions(open.path.clone()), req);
            }
            if self.confirm_delete {
                delete = ui.button(RichText::new("Wirklich löschen").color(BAD)).clicked();
                if ui.button("Abbrechen").clicked() {
                    self.confirm_delete = false;
                }
            } else if ui.button("Löschen").on_hover_text("Löscht die Notiz für alle im Projekt").clicked() {
                self.confirm_delete = true;
            }
        });
        store |= changed && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S));
        if open.clash {
            let text =
                "Jemand hat diese Notiz gerade geändert. Speichern ersetzt diese Fassung, sie bleibt im Verlauf.";
            ui.label(RichText::new(text).color(WARN));
        }
        if let Some((path, versions)) = self.versions.as_ref().filter(|(p, _)| *p == open.path) {
            card(ui, |ui| {
                ScrollArea::vertical().max_height(170.0).id_salt("versions").show(ui, |ui| {
                    for v in versions {
                        ui.horizontal(|ui| {
                            let load = ui.add_enabled(!v.deleted, egui::Button::new("Laden").small());
                            if load.clicked() {
                                let (project, path) = (project.to_string(), path.clone());
                                link.remote(
                                    For::Version(path.clone()),
                                    Req::NoteGet { project, path, rev: Some(v.rev) },
                                );
                            }
                            let what = if v.deleted { "gelöscht" } else { "gespeichert" };
                            ui.label(format!("{} {what} von", clock(v.updated)));
                            ui.label(RichText::new(&v.by).color(color_of(&v.by)));
                        });
                    }
                });
            });
        }
        ScrollArea::vertical().id_salt("text").auto_shrink(false).show(ui, |ui| {
            let edit = TextEdit::multiline(&mut open.text)
                .hint_text("Text der Notiz")
                .font(TextStyle::Monospace)
                .desired_width(f32::INFINITY);
            ui.add_sized(ui.available_size(), edit);
        });
        if discard {
            open.text = open.disk.clone();
            open.clash = false;
        }
        if store && save(&self.dir, &open.path, &open.text, notice) {
            open.disk = open.text.clone();
            open.clash = false;
        }
        if delete {
            match std::fs::remove_file(self.dir.join(&open.path)) {
                Ok(()) => self.open = None,
                Err(e) => *notice = Some((e.to_string(), true)),
            }
            self.confirm_delete = false;
            self.scan(status, project);
        }
    }
}

fn save(dir: &Path, path: &str, text: &str, notice: &mut Option<(String, bool)>) -> bool {
    let file = dir.join(path);
    let result = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, text));
    if let Err(e) = &result {
        *notice = Some((format!("Nicht gespeichert: {e}"), true));
    }
    result.is_ok()
}
