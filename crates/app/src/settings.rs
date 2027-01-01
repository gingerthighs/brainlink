use crate::link::{For, Link};
use crate::{clock, theme::*};
use brainlink_proto::ipc::{LocalReq, Status};
use brainlink_proto::*;
use eframe::egui::{self, Key, RichText, ScrollArea, TextEdit, Ui};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Settings {
    pub devices: Vec<Device>,
    /// Invitation that was just created.
    pub code: Option<String>,
    pub setup: Option<String>,
    invite_name: String,
    project_name: String,
    join_code: String,
    device_name: Option<String>,
    revoke: Option<String>,
    pub update: Update,
    checked: Option<Instant>,
}

const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Default, PartialEq)]
pub enum Update {
    #[default]
    Unknown,
    Checking,
    Current,
    /// Version and page.
    Available(String, String),
    Installing,
}

impl Settings {
    /// Looks again from time to time if the window stays open for days.
    pub fn keep_checking(&mut self, link: &Link) {
        let idle = matches!(self.update, Update::Unknown | Update::Current);
        if idle && self.checked.is_some_and(|at| at.elapsed() > CHECK_EVERY) {
            self.check_update(link);
        }
    }

    pub fn check_update(&mut self, link: &Link) {
        self.checked = Some(Instant::now());
        self.update = Update::Checking;
        link.run(For::UpdateCheck, &["update", "--check"]);
    }

    pub fn install_update(&mut self, link: &Link) {
        self.update = Update::Installing;
        link.run(For::Update, &["update"]);
    }

    fn version(&mut self, ui: &mut Ui, link: &Link) {
        ui.horizontal(|ui| {
            ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
            match &self.update {
                Update::Checking => drop(ui.label(weak("suche nach Updates …"))),
                Update::Installing => drop(ui.label(weak("Update wird installiert …"))),
                Update::Available(version, page) => {
                    let page = page.clone();
                    let clicked = primary(ui, &format!("Auf {version} aktualisieren")).clicked();
                    ui.hyperlink_to("Was ist neu?", page);
                    if clicked {
                        self.install_update(link);
                    }
                }
                Update::Unknown | Update::Current => {
                    let clicked = ui.small_button("Nach Updates suchen").clicked();
                    if self.update == Update::Current {
                        ui.label(weak("aktuell"));
                    }
                    if clicked {
                        self.check_update(link);
                    }
                }
            }
        });
    }
}

fn section(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).strong());
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

impl Settings {
    /// First start: nothing but the invitation matters.
    pub fn welcome(&mut self, ui: &mut Ui, link: &Link, notice: &mut Option<(String, bool)>) {
        let device = self.device_name.get_or_insert_with(|| {
            let name = std::env::var("COMPUTERNAME").ok().or_else(|| std::fs::read_to_string("/etc/hostname").ok());
            name.map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty()).unwrap_or_else(|| "pc".into())
        });
        ui.add_space(ui.available_height() * 0.2);
        ui.vertical_centered(|ui| {
            ui.set_max_width(460.0);
            ui.label(RichText::new("Willkommen bei BrainLink").heading());
            let label = ui.label(weak("Füge deine Einladung ein. Sie beginnt mit „brain1“."));
            ui.add_space(8.0);
            ui.add(TextEdit::multiline(&mut self.join_code).desired_rows(4).desired_width(f32::INFINITY))
                .labelled_by(label.id);
            ui.add(TextEdit::singleline(device).hint_text("Name dieses PCs").desired_width(f32::INFINITY));
            let ready = self.join_code.trim().starts_with("brain1");
            let clicked = ui.add_enabled_ui(ready, |ui| primary(ui, "Verbinden").clicked()).inner;
            if clicked {
                *notice = Some(("Verbinde …".into(), false));
                let (code, device) = (self.join_code.trim().to_string(), device.clone());
                link.ask(For::Join, LocalReq::Join { code, device });
            }
            if let Some((text, bad)) = notice {
                ui.label(RichText::new(text.as_str()).color(if *bad { BAD } else { WEAK }));
            }
        });
    }

    pub fn show(&mut self, ui: &mut Ui, link: &Link, status: &Status, project: &str) {
        ui.label(RichText::new("Einstellungen").heading());
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if !status.warnings.is_empty() {
                section(ui, "Hinweise", |ui| {
                    for w in &status.warnings {
                        ui.add(egui::Label::new(RichText::new(w).color(WARN)).wrap());
                    }
                });
            }
            section(ui, "Agents auf diesem PC", |ui| {
                ui.label(weak(
                    "Verbindet Claude Code, Codex und OpenCode. Andere Einstellungen bleiben, vorher wird kopiert.",
                ));
                if ui.button("Agents verbinden").clicked() {
                    self.setup = Some("…".into());
                    link.run(For::Setup, &["setup"]);
                }
                if let Some(text) = &self.setup {
                    ui.label(RichText::new(text.trim()).monospace());
                }
            });
            section(ui, "Projekte", |ui| {
                for p in &status.projects {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&p.id).strong());
                        let members: Vec<&str> = p.members.iter().map(|m| m.0.as_str()).collect();
                        ui.label(small(members.join(", ")));
                        for key in &p.keys {
                            ui.label(small(key.trim_start_matches("remote:")));
                        }
                    });
                }
                ui.horizontal(|ui| {
                    let edit =
                        TextEdit::singleline(&mut self.project_name).hint_text("Neues Projekt").desired_width(220.0);
                    let enter = ui.add(edit).lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui.button("Anlegen").clicked() || enter)
                        && let Some(id) = rules::slug(&self.project_name)
                    {
                        let name = std::mem::take(&mut self.project_name);
                        link.remote(For::Change, Req::ProjectCreate { id, name, keys: vec![] });
                    }
                });
                ui.label(small("Ordner verbinden: im Projektordner „brainlink link NAME“ ausführen."));
            });
            section(ui, "Einladen", |ui| {
                let to = if project.is_empty() { String::new() } else { format!(" ins Projekt „{project}“") };
                let own = "Dein eigener Name fügt einen weiteren PC von dir hinzu.";
                ui.label(weak(format!("Lädt eine Person{to} ein. {own}")));
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut self.invite_name).hint_text("Name").desired_width(220.0));
                    if ui.button("Einladung erstellen").clicked()
                        && let Some(user) = rules::slug(&self.invite_name)
                    {
                        let projects =
                            if project.is_empty() { vec![] } else { vec![(project.to_string(), Access::Write)] };
                        link.remote(For::Invite, Req::InviteCreate { user, owner: false, projects, ttl_hours: 48 });
                    }
                });
                if let Some(code) = &self.code {
                    ui.label(small("Gilt einmal, 48 Stunden lang. Nur über einen privaten Weg verschicken."));
                    ui.add(egui::Label::new(RichText::new(code).monospace()).wrap());
                    if ui.button("Kopieren").clicked() {
                        ui.ctx().copy_text(code.clone());
                    }
                }
            });
            section(ui, "Geräte", |ui| {
                for d in &self.devices {
                    ui.horizontal(|ui| {
                        dot(ui, if d.online { ACCENT } else { WEAK });
                        ui.label(RichText::new(&d.user).color(color_of(&d.user)));
                        ui.label(&d.name);
                        ui.label(small(if d.online { "online".into() } else { clock(d.last_seen) }));
                        if d.user == status.user && d.name == status.device {
                            ui.label(small("dieser PC"));
                        } else if self.revoke.as_deref() == Some(&d.id) {
                            if ui.button(RichText::new("Wirklich sperren").color(BAD)).clicked() {
                                link.remote(For::Change, Req::DeviceRevoke { id: d.id.clone() });
                            }
                        } else if ui.small_button("Sperren").clicked() {
                            self.revoke = Some(d.id.clone());
                        }
                    });
                }
            });
            section(ui, "Dieser PC", |ui| {
                self.version(ui, link);
                ui.label(format!("{} auf {}", status.user, status.device));
                ui.horizontal(|ui| {
                    ui.label(weak(status.vault.display().to_string()));
                    if ui.small_button("Öffnen").clicked() {
                        crate::link::open(&status.vault);
                    }
                });
            });
            ui.add_space(20.0);
        });
    }
}
