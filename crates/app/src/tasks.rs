use crate::link::{For, Link};
use crate::{clock, theme::*};
use brainlink_proto::*;
use eframe::egui::{self, Key, RichText, ScrollArea, TextEdit, Ui};

const COLUMNS: [(TaskState, &str); 4] = [
    (TaskState::Open, "Offen"),
    (TaskState::Doing, "In Arbeit"),
    (TaskState::Blocked, "Blockiert"),
    (TaskState::Done, "Erledigt"),
];

#[derive(Default)]
pub struct Tasks {
    pub list: Vec<Task>,
    title: String,
    open: Option<i64>,
    note: String,
}

impl Tasks {
    pub fn set(&mut self, task: Task) {
        self.list.retain(|t| t.id != task.id);
        self.list.insert(0, task);
    }

    pub fn show(&mut self, ui: &mut Ui, link: &Link, project: &str, user: &str, agents: &[Agent]) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Aufgaben").heading());
            let edit = TextEdit::singleline(&mut self.title).hint_text("Neue Aufgabe").desired_width(360.0);
            let response = ui.add(edit);
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.button("Anlegen").clicked() || enter) && !self.title.trim().is_empty() {
                let req = Req::TaskAdd {
                    project: project.into(),
                    title: std::mem::take(&mut self.title),
                    body: String::new(),
                    by: user.into(),
                    assignee: None,
                    git: GitRef::default(),
                };
                link.remote(For::Change, req);
                response.request_focus();
            }
        });
        ui.add_space(8.0);
        let mut change = None;
        ui.columns(COLUMNS.len(), |columns| {
            for (ui, (state, name)) in columns.iter_mut().zip(COLUMNS) {
                let count = self.list.iter().filter(|t| t.state == state).count();
                ui.label(small(format!("{}  {count}", name.to_uppercase())));
                ScrollArea::vertical().id_salt(name).auto_shrink(false).show(ui, |ui| {
                    for task in self.list.iter().filter(|t| t.state == state) {
                        let open = self.open == Some(task.id);
                        let response = card(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let text = RichText::new(format!("#{} {}", task.id, task.title));
                            if ui.add(egui::Button::new(text).frame(false).wrap()).clicked() {
                                self.open = (!open).then_some(task.id);
                                self.note.clear();
                            }
                            let who = task.assignee.as_deref().unwrap_or("niemand");
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(who).small().color(task.assignee.as_deref().map_or(WEAK, color_of)),
                                );
                                ui.label(small(clock(task.updated)));
                            });
                            if open {
                                details(ui, task, &mut self.note, agents, user, &mut change);
                            }
                        });
                        if !open && !task.body.is_empty() {
                            response.response.on_hover_text(&task.body);
                        }
                    }
                });
            }
        });
        if let Some(req) = change {
            link.remote(For::Change, req);
        }
    }
}

fn details(ui: &mut Ui, task: &Task, note: &mut String, agents: &[Agent], user: &str, change: &mut Option<Req>) {
    let update =
        |state, assignee, note| Some(Req::TaskUpdate { id: task.id, state, assignee, note, by: user.to_string() });
    if !task.body.is_empty() {
        ui.add(egui::Label::new(weak(&task.body)).wrap());
    }
    ui.horizontal_wrapped(|ui| {
        for (state, name) in COLUMNS.iter().filter(|(s, _)| *s != task.state) {
            if ui.small_button(*name).clicked() {
                // Moving a task must not take it away from its agent.
                let keep = Some(task.assignee.clone().unwrap_or_default());
                *change = update(Some(*state), keep, None);
            }
        }
    });
    let current = task.assignee.clone().unwrap_or_default();
    let mut chosen = current.clone();
    egui::ComboBox::from_id_salt(("assignee", task.id))
        .selected_text(if current.is_empty() { "zuweisen …" } else { &current })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut chosen, String::new(), "niemand");
            ui.selectable_value(&mut chosen, user.to_string(), user);
            for a in agents.iter().filter(|a| a.project == task.project && a.state != AgentState::Gone) {
                ui.selectable_value(&mut chosen, a.handle.clone(), &a.handle);
            }
        })
        .response
        .on_hover_text("Zuständig");
    if chosen != current {
        *change = update(None, Some(chosen), None);
    }
    let response = ui.add(TextEdit::singleline(note).hint_text("Notiz anhängen").desired_width(f32::INFINITY));
    if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !note.trim().is_empty() {
        *change = update(None, None, Some(std::mem::take(note)));
    }
}
