// Conversations: of a project with its topics, and private ones.

import { ask, inApp } from "./api.js";
import { ago, capital, day, excerpt, h, markdown, mood, slug, time, who } from "./core.js";
import { activeAgents, lastRead, loadHistory, markRead, partner, privateChats, project as projectOf, state, unread } from "./store.js";
import { attempt, avatar, button, dialog, empty, goto, icon, name, stack, toast } from "./parts.js";
import { links } from "./notes.js";

export const privateAddress = (handle) => `#/privat/${encodeURIComponent([state.me.user, handle].sort().join("|"))}`;
const agentOf = (handle) => state.agents.find((a) => a.handle === handle);
const both = (conv) => { const [a, b] = conv.split("|"); return a !== state.me.user && b !== state.me.user ? `${who(a).name} und ${who(b).name}` : who(partner(conv)).name; };

export function chatView({ project, rest }) {
  let topic = project ? rest.join("/") : "", conv = project ? `#${project}${topic ? `/${topic}` : ""}` : rest[0] ?? privateChats()[0]?.conv, since = lastRead(conv), draft = "", pick = 0, paint = () => {}, field = null;

  const thread = () => state.history.get(conv);
  const load = () => { if (conv) loadHistory(conv).then(() => { since = lastRead(conv); markRead(conv); bottom(true); }); };
  /// Stays at the newest message, unless somebody is reading further up.
  function bottom(force) {
    const box = document.querySelector(".thread");
    if (box && (force || box.scrollHeight - box.scrollTop - box.clientHeight < 160)) requestAnimationFrame(() => { box.scrollTop = box.scrollHeight; });
  }
  load();

  // --- who can be mentioned ---

  function suggestions() {
    const typed = /(?:^|\s)@([a-z0-9/-]*)$/i.exec(draft);
    if (!typed || !project) return [];
    const p = projectOf(project), want = typed[1].toLowerCase();
    const names = [...activeAgents(project).map((a) => who(a.handle).address), ...(p?.members.map((m) => m[0]) ?? []), "all"];
    // "@login" finds anna/login-rework as well.
    return names.filter((x) => x !== want && (x.startsWith(want) || x.split(/[/-]/).some((part) => part.startsWith(want)))).slice(0, 6);
  }
  function complete(handle) {
    draft = draft.replace(/@[a-z0-9/-]*$/i, `@${handle} `);
    field.value = draft;
    pick = 0;
    field.focus();
    paint();
  }
  const send = attempt(async () => {
    const body = draft.trim();
    if (!body) return;
    draft = "";
    field.value = "";
    grow();
    paint();
    try {
      const res = await ask("msg_send", { id: "", from: state.me.user, to: project ? conv : partner(conv), body, git: {} });
      if (res.type !== "message") toast("Offline. Die Nachricht geht raus, sobald die Verbindung steht.");
    } catch (e) {
      draft = body;
      field.value = body;
      throw e;
    }
    bottom(true);
  });
  function grow() {
    field.style.height = "auto";
    field.style.height = `${Math.min(field.scrollHeight, 220)}px`;
  }

  // --- left: conversations ---

  function rooms() {
    const line = (c, label, sign, href) => {
      const last = state.chats.get(c);
      return h("a", { class: `room${unread(c) && c !== conv ? " unread" : ""}`, href, "aria-current": c === conv ? "page" : null, key: c }, sign,
        h("span", { class: "grow" }, h("span", { class: "room-head" }, h("b", {}, label), last ? h("time", {}, ago(last.at).replace(/^vor |, .*/g, "").replace("gerade eben", "jetzt")) : ""),
          last ? h("small", {}, `${last.from === state.me.user ? "Du" : who(last.from).name}: ${excerpt(last.body, 80)}`) : ""));
    };
    if (!project) {
      return [h("header", { class: "section-head" }, h("h2", {}, "Privat"), button("", newPrivate, { icon: "plus", title: "Neue private Nachricht", kind: "quiet" })),
        privateChats().map((m) => line(m.conv, both(m.conv), avatar(partner(m.conv), 34, state.agents.find((a) => a.handle === partner(m.conv)) ?? state.people.find((x) => x.name === partner(m.conv)) ?? {}), `#/privat/${encodeURIComponent(m.conv)}`))];
    }
    const topics = [...state.chats.keys()].filter((c) => c.startsWith(`#${project}/`)).sort();
    if (topic && !topics.includes(conv)) topics.push(conv);
    const sign = h("span", { class: "room-sign" }, icon("hash", 16));
    return [h("header", { class: "section-head" }, h("h2", {}, "Themen"), inApp ? button("", newTopic, { icon: "plus", title: "Neues Thema", kind: "quiet" }) : ""),
      line(`#${project}`, "Allgemein", sign.cloneNode(true), `#/p/${project}/chat`), topics.map((c) => line(c, capital(c.split("/")[1]), sign.cloneNode(true), `#/p/${project}/chat/${c.split("/")[1]}`))];
  }
  function newTopic() {
    let text = "";
    dialog("Neues Thema", (close) => h("form", { onsubmit: attempt(async (e) => {
      e.preventDefault();
      if (!slug(text)) throw new Error("Bitte einen Namen eingeben.");
      close();
      goto(`#/p/${project}/chat/${slug(text)}`);
    }) }, h("label", {}, "Worum geht es?", h("input", { required: true, maxlength: 40, placeholder: "zum Beispiel Design", oninput: (e) => { text = e.target.value; } })),
    h("footer", {}, button("Abbrechen", close), button("Anlegen", null, { kind: "primary", type: "submit" }))));
  }

  // --- the messages ---

  function messages() {
    const list = thread();
    if (!list) return h("p", { class: "weak pad" }, "Lädt …");
    if (!list.length) return h("div", { class: "centre" }, empty("chat", "Noch still hier", project ? "Hier sprechen sich Agents und Menschen ab. Mit @name weckst du einen Agent." : "Schreib die erste Nachricht."));
    const out = [], context = project ? links(project, "") : {};
    let last = null, marked = false;
    for (const m of list) {
      const newDay = !last || day(last.at) !== day(m.at), isNew = !marked && since && m.seq > since && m.from !== state.me.user;
      if (newDay) out.push(h("div", { class: "day", key: `day-${m.id}` }, day(m.at)));
      if (isNew) { marked = true; out.push(h("div", { class: "fresh", key: "fresh" }, "Neu")); }
      const same = last && !newDay && !isNew && last.from === m.from && m.at - last.at < 5 * 60000;
      const mine = m.from === state.me.user, me = m.mentions?.some((x) => x === state.me.user || x === "all") && !mine;
      out.push(h("article", { class: `message${same ? " same" : ""}${mine ? " mine" : ""}${me ? " to-me" : ""}`, key: m.id }, same ? h("time", { class: "side-time" }, time(m.at)) : avatar(m.from, 38, state.agents.find((a) => a.handle === m.from && a.state !== "gone") ?? {}),
        h("div", { class: "grow" }, same ? "" : h("header", {}, name(m.from), h("time", {}, time(m.at)), m.git?.branch ? h("span", { class: "weak" }, icon("branch", 12), m.git.branch) : ""), markdown(m.body, context))));
      last = m;
    }
    return out;
  }

  function composer() {
    if (!inApp) return h("p", { class: "note-line" }, icon("eye", 15), "Zum Mitlesen. Schreiben kannst du in der App.");
    const fits = suggestions(), other = conv && !project ? partner(conv) : null;
    if (other === "brainlink") return h("p", { class: "note-line" }, icon("eye", 15), "Mitteilungen von BrainLink selbst. Antworten kannst du hier nicht.");
    const keys = (e) => {
      if (fits.length && ["ArrowDown", "ArrowUp", "Tab", "Enter"].includes(e.key) && !e.shiftKey) {
        e.preventDefault();
        if (e.key === "ArrowDown" || e.key === "ArrowUp") { pick = (pick + (e.key === "ArrowDown" ? 1 : fits.length - 1)) % fits.length; return paint(); }
        return complete(fits[pick] ?? fits[0]);
      }
      if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); send(); }
    };
    return [other && agentOf(other)?.deaf ? h("p", { class: "note-line", key: "asleep" }, icon("clock", 15), mood(agentOf(other))[1]) : "",
    h("div", { class: "composer", key: "composer" }, fits.length ? h("div", { class: "suggest", role: "listbox" }, fits.map((x, i) => h("button", { type: "button", role: "option", "aria-selected": String(i === pick), onclick: () => complete(x) },
      x === "all" ? [icon("team", 18), h("b", {}, "Alle")] : [avatar(x, 22), name(x)], h("small", {}, `@${x}`)))) : "",
    h("textarea", { key: "draft", rows: 1, placeholder: project ? "Nachricht schreiben … @name weckt einen Agent" : `Nachricht an ${who(partner(conv)).name}`, "aria-label": "Nachricht", oninput: (e) => { field = e.target; draft = e.target.value; pick = 0; grow(); paint(); }, onfocus: (e) => { field = e.target; }, onkeydown: keys }),
    button("", send, { icon: "send", title: "Senden (Enter)", kind: "primary round", disabled: !draft.trim() }))];
  }

  return {
    title: project ? "Chat" : "Privat",
    full: true,
    paints: (run) => { paint = run; },
    hear(event) {
      if (event.event === "message" && event.conv === conv) { if (!document.hidden) markRead(conv); bottom(event.from === state.me.user); }
    },
    render() {
      const p = project && projectOf(project), here = project ? activeAgents(project) : [], other = !project && conv ? partner(conv) : null;
      const agent = other && agentOf(other);
      const open = project ? true : Boolean(conv);
      return h("div", { class: `chat${project ? "" : " private"}` }, h("aside", { class: "rooms" }, rooms()), open ? h("section", { class: "conversation" },
        h("header", { class: "conversation-head" }, project ? [h("h2", {}, icon("hash", 18), topic ? capital(topic) : "Allgemein"), h("span", { class: "grow" }), stack([...here.map((a) => ({ ...a, name: a.handle })), ...(p?.members ?? []).map(([n]) => state.people.find((x) => x.name === n) ?? { name: n })], 28, 7)]
          : [avatar(other, 36, agent ?? state.people.find((x) => x.name === other) ?? {}), h("div", { class: "grow" }, h("h2", {}, both(conv)), h("p", { class: "weak" }, agent ? `${who(other).program} von ${who(other).person} · ${agent.note || mood(agent)[0]}` : other === "brainlink" ? "Nur du siehst das." : "Nur ihr zwei seht das."))]),
        h("div", { class: "thread", key: conv, tabindex: 0, "aria-label": "Nachrichten" }, h("div", { class: "thread-inner" }, messages())), composer())
        : h("div", { class: "centre" }, empty("chat", "Noch keine privaten Nachrichten", "Hier landet, was nur dich und einen anderen Menschen oder Agent angeht.", button("Jemandem schreiben", newPrivate, { icon: "plus", kind: "primary" }))));
    },
  };
}

/// Choose whom to write to.
export function newPrivate() {
  const all = [...state.people.filter((p) => p.name !== state.me.user).map((p) => ({ handle: p.name, about: p, text: p.online ? "online" : "offline" })),
    ...activeAgents().map((a) => ({ handle: a.handle, about: a, text: a.note || mood(a)[0] }))];
  dialog("Wem schreiben?", (close) => all.length ? h("div", { class: "lines" }, all.map((x) => h("button", { type: "button", class: "line tall", onclick: () => { close(); goto(privateAddress(x.handle)); } },
    avatar(x.handle, 34, x.about), h("span", { class: "grow" }, name(x.handle), h("small", {}, x.text))))) : h("p", { class: "weak" }, "Gerade ist niemand sonst da."));
}

