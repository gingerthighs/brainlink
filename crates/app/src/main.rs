#![windows_subsystem = "windows"]
//! The BrainLink window. It only runs while it is open: everything that has to
//! go on in the background happens in the `brainlink` service.

mod chat;
mod link;
mod notes;
mod settings;
mod tasks;
mod theme;
#[cfg(test)]
mod ui_test;

use brainlink_proto::ipc::{LocalReq, LocalRes, Status};
use brainlink_proto::*;
use eframe::egui::{self, Panel, RichText, Ui};
use link::{For, Link};
use settings::Update;
use theme::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum View {
    Chat,
    Notes,
    Tasks,
    Settings,
}

struct App {
    link: Link,
    status: Option<Status>,
    /// Shown at the bottom until the next action.
    notice: Option<(String, bool)>,
    view: View,
    project: String,
    agents: Vec<Agent>,
    chat: chat::Chat,
    notes: notes::Notes,
    tasks: tasks::Tasks,
    settings: settings::Settings,
}

fn main() -> eframe::Result {
    // At login, Windows starts this program instead of the service itself,
    // because a console program would open a window.
    if std::env::args().nth(1).as_deref() == Some("background") {
        link::start_service();
        return Ok(());
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/brainlink.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("BrainLink")
            .with_app_id("brainlink")
            .with_icon(icon)
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([760.0, 460.0]),
        ..Default::default()
    };
    eframe::run_native("BrainLink", options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))))
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        theme::apply(ctx);
        let link = Link::new(ctx);
        link.ask(For::Status, LocalReq::Status);
        let mut settings = settings::Settings::default();
        if std::env::var_os("BRAINLINK_NO_UPDATE_CHECK").is_none() {
            settings.check_update(&link);
        }
        Self {
            link,
            status: None,
            notice: None,
            // `brainlink-app notes` opens a view directly.
            view: match std::env::args().nth(1).as_deref() {
                Some("notes") => View::Notes,
                Some("tasks") => View::Tasks,
                Some("settings") => View::Settings,
                _ => View::Chat,
            },
            project: String::new(),
            agents: Vec::new(),
            chat: Default::default(),
            notes: Default::default(),
            tasks: Default::default(),
            settings,
        }
    }

    fn user(&self) -> String {
        self.status.as_ref().map(|s| s.user.clone()).unwrap_or_default()
    }

    fn load(&mut self) {
        self.link.ask(For::Status, LocalReq::Status);
        self.link.ask(For::Chats, LocalReq::Chats);
        self.link.remote(For::Agents, Req::AgentList { project: None });
        self.link.remote(For::Devices, Req::DeviceList);
        self.load_project();
    }

    fn load_project(&mut self) {
        if self.project.is_empty() {
            return;
        }
        if !self.chat.conv.starts_with(&format!("#{}", self.project)) {
            self.chat.open(&self.link, format!("#{}", self.project));
        } else {
            self.chat.open(&self.link, self.chat.conv.clone());
        }
        let req = Req::TaskList { project: self.project.clone(), include_done: true };
        self.link.remote(For::Tasks(self.project.clone()), req);
        self.notes.scan(self.status.as_ref(), &self.project);
    }

    fn receive(&mut self) {
        while let Some((what, res)) = self.link.next() {
            match (what, res) {
                (For::Status, LocalRes::Status(s)) => {
                    let first = self.status.as_ref().is_none_or(|old| !old.joined) && s.joined;
                    if !s.projects.iter().any(|p| p.id == self.project) {
                        self.project = s.projects.first().map(|p| p.id.clone()).unwrap_or_default();
                        self.status = Some(s);
                        self.load_project();
                    } else {
                        self.status = Some(s);
                    }
                    if first {
                        self.load();
                    }
                }
                (For::Live, LocalRes::Event { event }) => self.event(event),
                (For::Live, _) => self.load(),
                (For::Chats, LocalRes::Messages { messages }) => self.chat.set_chats(messages),
                (For::History(conv), LocalRes::Messages { messages }) => self.chat.set_history(conv, messages),
                (For::Agents, LocalRes::Remote { res: Res::Agents { agents } }) => self.agents = agents,
                (For::Tasks(project), LocalRes::Remote { res: Res::Tasks { tasks } }) if project == self.project => {
                    self.tasks.list = tasks;
                }
                (For::Hits(query), LocalRes::Remote { res: Res::Hits { hits } }) => self.notes.set_hits(query, hits),
                (For::Versions(path), LocalRes::Remote { res: Res::Notes { notes } }) => {
                    self.notes.versions = Some((path, notes));
                }
                (For::Version(path), LocalRes::Remote { res: Res::Note(note) }) => self.notes.restore(path, note),
                (For::Devices, LocalRes::Remote { res: Res::Devices { devices } }) => self.settings.devices = devices,
                (For::Invite, LocalRes::Remote { res: Res::Invite { code, .. } }) => self.settings.code = Some(code),
                (For::Sent, LocalRes::Remote { res }) => {
                    if !matches!(res, Res::Message(_)) {
                        self.notice = Some(("Offline. Die Nachricht geht nach dem Verbinden raus.".into(), false));
                    }
                }
                (For::Change, LocalRes::Remote { .. }) => self.load(),
                (For::Join, LocalRes::Text { text }) => {
                    self.notice = Some((format!("Verbunden als {text}."), false));
                    self.load();
                }
                (For::Setup, LocalRes::Text { text }) => self.settings.setup = Some(text),
                (For::UpdateCheck, LocalRes::Text { text }) => {
                    self.settings.update = match text.split_once('\n') {
                        Some((version, page)) => Update::Available(version.trim().into(), page.trim().into()),
                        None => Update::Current,
                    };
                }
                // Being offline is no reason for a message.
                (For::UpdateCheck, LocalRes::Error { .. }) => self.settings.update = Update::Unknown,
                (For::Update, LocalRes::Text { .. }) => {
                    if !cfg!(windows) {
                        link::restart();
                    }
                    self.link.close();
                }
                (For::Update, LocalRes::Error { message }) => {
                    self.settings.update = Update::Unknown;
                    self.notice = Some((format!("Update fehlgeschlagen: {message}"), true));
                }
                // Expected while offline: the status line already says so.
                (For::Agents | For::Devices | For::Tasks(_), LocalRes::Error { .. }) => {}
                (_, LocalRes::Error { message }) => self.notice = Some((message, true)),
                _ => {}
            }
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                let here = self.view == View::Chat && self.chat.conv == m.conv;
                self.chat.add(m, here);
            }
            Event::Agent(agent) => match self.agents.iter_mut().find(|a| a.handle == agent.handle) {
                Some(known) => *known = agent,
                None => self.agents.push(agent),
            },
            Event::Task(task) if task.project == self.project => self.tasks.set(task),
            Event::NoteChanged { project, .. } if project == self.project => {
                self.notes.scan(self.status.as_ref(), &self.project);
            }
            Event::Resync | Event::ProjectsChanged => self.load(),
            _ => {}
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new("BrainLink").heading().strong());
        ui.add_space(4.0);
        let projects = self.status.as_ref().map(|s| s.projects.clone()).unwrap_or_default();
        let before = self.project.clone();
        if !projects.is_empty() {
            let choice =
                egui::ComboBox::from_id_salt("project").selected_text(&self.project).width(ui.available_width());
            let choice = choice.show_ui(ui, |ui| {
                for p in &projects {
                    ui.selectable_value(&mut self.project, p.id.clone(), &p.id);
                }
            });
            choice.response.on_hover_text("Projekt");
        }
        if before != self.project {
            self.notes = Default::default();
            self.tasks = Default::default();
            self.load_project();
        }
        ui.add_space(8.0);
        let unread = self.chat.unread_total();
        let open = self.tasks.list.iter().filter(|t| t.state != TaskState::Done).count();
        let count = |n: usize| if n > 0 { format!("  {n}") } else { String::new() };
        for (view, name) in [
            (View::Chat, format!("Chat{}", count(unread))),
            (View::Notes, "Notizen".to_string()),
            (View::Tasks, format!("Aufgaben{}", count(open))),
            (View::Settings, "Einstellungen".to_string()),
        ] {
            let selected = self.view == view;
            let text = RichText::new(name).color(if selected { ACCENT } else { TEXT });
            let button = egui::Button::selectable(selected, text).min_size([ui.available_width(), 32.0].into());
            if ui.add(button).clicked() {
                self.view = view;
                if view == View::Chat {
                    self.chat.seen();
                }
            }
        }
        ui.add_space(12.0);
        ui.label(small("ONLINE"));
        let mut write_to = None;
        egui::ScrollArea::vertical().max_height((ui.available_height() - 64.0).max(40.0)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.spacing_mut().interact_size.y = 20.0;
            let online = self.agents.iter().filter(|a| a.state != AgentState::Gone && a.project == self.project);
            let mut any = false;
            for a in online {
                any = true;
                let response = ui
                    .horizontal(|ui| {
                        dot(ui, if a.state == AgentState::Working { ACCENT } else { WEAK });
                        let name = RichText::new(&a.handle).color(color_of(&a.handle));
                        ui.add(egui::Button::new(name).frame(false).truncate())
                    })
                    .inner;
                let state = if a.state == AgentState::Working { "arbeitet" } else { "bereit" };
                let mut info = format!("{state} auf {}", a.device);
                for extra in [a.git.label(), a.note.clone()].iter().filter(|t| !t.is_empty()) {
                    info.push('\n');
                    info.push_str(extra);
                }
                if response.on_hover_text(format!("{info}\n\nKlick: private Nachricht")).clicked() {
                    write_to = Some(a.handle.clone());
                }
                if !a.note.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(17.0);
                        ui.add(egui::Label::new(small(&a.note)).truncate());
                    });
                }
            }
            if !any {
                ui.label(small("Gerade kein Agent in diesem Projekt."));
            }
        });
        if let Some(handle) = write_to
            && let Ok(conv) = rules::conv_for(&self.user(), &handle)
        {
            self.view = View::Chat;
            self.chat.open(&self.link, conv);
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let Some(s) = &self.status else { return };
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let (color, text) = match (s.connected, s.path.as_str(), s.rtt_ms) {
                    (false, ..) => (BAD, "offline".to_string()),
                    (_, "relay", Some(ms)) => (WARN, format!("über Relay, {ms} ms")),
                    (_, "direct", Some(ms)) => (ACCENT, format!("direkt, {ms} ms")),
                    _ => (ACCENT, "verbunden".to_string()),
                };
                dot(ui, color);
                ui.label(small(text));
            });
            ui.label(small(format!("{} · {}", s.user, s.device)));
            match &self.settings.update {
                Update::Available(version, _) => {
                    if primary(ui, &format!("Update auf {version}")).clicked() {
                        self.settings.install_update(&self.link);
                    }
                }
                Update::Installing => drop(ui.label(small("Update wird installiert …"))),
                _ => {}
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.receive();
        self.settings.keep_checking(&self.link);
        let Some(status) = &self.status else {
            egui::CentralPanel::default().show(ui, |ui| match &self.notice {
                Some((text, _)) => hint(ui, "Kein Kontakt zum Dienst", text),
                None => hint(ui, "BrainLink", "Starte den Hintergrunddienst …"),
            });
            return;
        };
        if !status.joined {
            egui::CentralPanel::default().show(ui, |ui| self.settings.welcome(ui, &self.link, &mut self.notice));
            return;
        }
        let side = egui::Frame::new().fill(SIDE).inner_margin(egui::Margin::symmetric(12, 8));
        Panel::left("side").exact_size(210.0).resizable(false).frame(side).show(ui, |ui| self.sidebar(ui));
        if let Some((text, bad)) = self.notice.clone() {
            let frame = egui::Frame::new().fill(CARD).inner_margin(egui::Margin::symmetric(14, 8));
            Panel::bottom("notice").frame(frame).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("Schließen").clicked() {
                        self.notice = None;
                    }
                    ui.add(egui::Label::new(RichText::new(text).color(if bad { BAD } else { TEXT })).wrap());
                });
            });
        }
        let frame = egui::Frame::new().fill(BACK).inner_margin(egui::Margin::symmetric(18, 14));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let user = self.user();
            if self.project.is_empty() && self.view != View::Settings {
                hint(
                    ui,
                    "Noch kein Projekt",
                    "Unter „Einstellungen“ anlegen, oder im Projektordner: brainlink link NAME --new",
                );
                return;
            }
            match self.view {
                View::Chat => self.chat.show(ui, &self.link, &self.project, &user, &self.agents),
                View::Notes => self.notes.show(ui, &self.link, self.status.as_ref(), &self.project, &mut self.notice),
                View::Tasks => self.tasks.show(ui, &self.link, &self.project, &user, &self.agents),
                View::Settings => {
                    let status = self.status.clone().unwrap_or_default();
                    self.settings.show(ui, &self.link, &status, &self.project);
                }
            }
        });
    }
}

fn clock(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(at) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let today = at.date_naive() == Local::now().date_naive();
    at.format(if today { "%H:%M" } else { "%d.%m. %H:%M" }).to_string()
}
