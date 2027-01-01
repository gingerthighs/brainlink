use crate::link::{For, Link};
use crate::{clock, theme::*};
use brainlink_proto::ipc::LocalReq;
use brainlink_proto::*;
use eframe::egui::{self, Align, Key, Layout, Panel, RichText, ScrollArea, TextEdit, Ui};
use std::collections::HashMap;

#[derive(Default)]
pub struct Chat {
    pub conv: String,
    /// Newest message of every chat, newest first.
    chats: Vec<Message>,
    list: Vec<Message>,
    draft: String,
    topic: String,
    unread: HashMap<String, usize>,
}

impl Chat {
    pub fn open(&mut self, link: &Link, conv: String) {
        if conv != self.conv {
            self.list.clear();
            self.conv = conv.clone();
        }
        self.unread.remove(&conv);
        link.ask(For::History(conv.clone()), LocalReq::History { conv, limit: 300 });
    }

    pub fn seen(&mut self) {
        self.unread.remove(&self.conv);
    }

    pub fn unread_total(&self) -> usize {
        self.unread.values().sum()
    }

    pub fn set_chats(&mut self, chats: Vec<Message>) {
        self.chats = chats;
    }

    pub fn set_history(&mut self, conv: String, list: Vec<Message>) {
        if conv == self.conv {
            self.list = list;
        }
    }

    pub fn add(&mut self, m: Message, visible: bool) {
        self.chats.retain(|c| c.conv != m.conv);
        self.chats.insert(0, m.clone());
        if !visible {
            *self.unread.entry(m.conv.clone()).or_default() += 1;
        }
        if m.conv == self.conv && !self.list.iter().any(|k| k.seq == m.seq) {
            self.list.push(m);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, link: &Link, project: &str, user: &str, agents: &[Agent]) {
        let side = egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 14, top: 0, bottom: 0 });
        Panel::left("chats").exact_size(220.0).resizable(false).frame(side).show(ui, |ui| {
            self.chat_list(ui, link, project, user);
        });
        let frame = egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 0, top: 0, bottom: 0 });
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.label(RichText::new(title(&self.conv, user)).heading());
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                self.composer(ui, link, user, agents);
                ui.add_space(4.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| self.messages(ui));
                });
            });
        });
    }

    fn chat_list(&mut self, ui: &mut Ui, link: &Link, project: &str, user: &str) {
        let group = format!("#{project}");
        let mut convs = vec![group.clone()];
        let topic = format!("{group}/");
        convs.extend(self.chats.iter().map(|m| m.conv.clone()).filter(|c| c.starts_with(&topic)));
        let split = convs.len();
        convs.extend(self.chats.iter().map(|m| m.conv.clone()).filter(|c| !c.starts_with('#')));
        ui.label(small("GRUPPE"));
        let mut chosen = None;
        for (i, conv) in convs.iter().enumerate() {
            if i == split {
                ui.add_space(8.0);
                ui.label(small("PRIVAT"));
            }
            let unread = self.unread.get(conv).copied().unwrap_or(0);
            let mut text = RichText::new(title(conv, user));
            if unread > 0 {
                text = RichText::new(format!("{}  {unread}", title(conv, user))).color(ACCENT).strong();
            }
            let button = egui::Button::selectable(*conv == self.conv, text).truncate();
            if ui.add(button.min_size([ui.available_width(), 28.0].into())).clicked() {
                chosen = Some(conv.clone());
            }
            if i + 1 == split {
                let hint =
                    TextEdit::singleline(&mut self.topic).hint_text("+ neues Thema").desired_width(f32::INFINITY);
                let response = ui.add(hint);
                if response.lost_focus()
                    && ui.input(|i| i.key_pressed(Key::Enter))
                    && let Some(id) = rules::slug(&self.topic)
                {
                    chosen = Some(format!("{topic}{id}"));
                    self.topic.clear();
                }
            }
        }
        if let Some(conv) = chosen {
            self.open(link, conv);
        }
    }

    fn messages(&self, ui: &mut Ui) {
        if self.list.is_empty() {
            hint(ui, "Noch still hier", "Agents schreiben mit msg_send, du unten im Feld.");
            return;
        }
        let mut last: Option<&Message> = None;
        for m in &self.list {
            let same = last.is_some_and(|l| l.from == m.from && m.at - l.at < 5 * 60_000);
            if !same {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&m.from).color(color_of(&m.from)).strong());
                    ui.label(small(clock(m.at)));
                    let place = m.git.label();
                    if !place.is_empty() {
                        ui.label(small(place));
                    }
                });
            }
            ui.add(egui::Label::new(&m.body).wrap().selectable(true));
            last = Some(m);
        }
        ui.add_space(6.0);
    }

    fn composer(&mut self, ui: &mut Ui, link: &Link, user: &str, agents: &[Agent]) {
        let id = ui.scope_id().with("draft");
        // Enter sends, Shift+Enter starts a new line.
        let enter =
            ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
        let mut send = enter;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                send |= primary(ui, "Senden").clicked();
                let edit = TextEdit::multiline(&mut self.draft)
                    .id(id)
                    .hint_text("Nachricht … (@name weckt einen Agent)")
                    .desired_rows(2)
                    .desired_width(f32::INFINITY);
                ui.add(edit);
            });
        });
        // Suggestions for a mention that is being typed.
        let word = self.draft.rsplit(char::is_whitespace).next().unwrap_or("");
        if let Some(start) = word.strip_prefix('@').filter(|_| self.conv.starts_with('#')) {
            let online = agents.iter().filter(|a| a.state != AgentState::Gone).map(|a| a.handle.as_str());
            let fits: Vec<&str> =
                online.chain(["all"]).filter(|h| h.starts_with(start) && *h != start).take(6).collect();
            let keep = self.draft.len() - start.len();
            let mut picked = None;
            ui.horizontal_wrapped(|ui| {
                for handle in fits {
                    if ui.small_button(format!("@{handle}")).clicked() {
                        picked = Some(handle.to_string());
                    }
                }
            });
            if let Some(handle) = picked {
                self.draft.truncate(keep);
                self.draft.push_str(&handle);
                self.draft.push(' ');
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        if send && !self.draft.trim().is_empty() {
            let to = match rules::parse_conv(&self.conv) {
                Ok(rules::Conv::Private(a, b)) => if a == user { b } else { a }.to_string(),
                _ => self.conv.clone(),
            };
            let body = std::mem::take(&mut self.draft).trim().to_string();
            let req = Req::MsgSend { id: String::new(), from: user.into(), to, body, git: GitRef::default() };
            link.remote(For::Sent, req);
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
}

/// The name of a chat as `user` sees it.
fn title(conv: &str, user: &str) -> String {
    match rules::parse_conv(conv) {
        Ok(rules::Conv::Private(a, b)) if a == user => b.into(),
        Ok(rules::Conv::Private(a, b)) if b == user => a.into(),
        // Two agents, and one of them is ours.
        Ok(rules::Conv::Private(a, b)) => format!("{a} und {b}"),
        _ => conv.into(),
    }
}
