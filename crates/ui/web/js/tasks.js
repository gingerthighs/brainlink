// The board: who does what, and what is stuck.

import { ask, inApp } from "./api.js";
import { ago, excerpt, h, markdown, stamp, who } from "./core.js";
import { activeAgents, project as projectOf, state, stuck } from "./store.js";
import { attempt, avatar, button, dialog, empty, icon, name, STATES, toast } from "./parts.js";
import { links } from "./notes.js";

/// Notes that agents add to a task are lines that start with `[address]`.
function split(body) {
  const text = [], notes = [];
  for (const line of body.split("\n")) {
    const m = line.match(/^\[([a-z0-9-]+(?:\/[a-z0-9-]+)?)\]\s*(.*)/);
    if (m) notes.push({ by: m[1], text: m[2] });
    else if (notes.length && line.trim()) notes.at(-1).text += `\n${line}`;
    else text.push(line);
  }
  return { text: text.join("\n").trim(), notes };
}

export function tasksView({ project, rest }) {
  let adding = false, over = null, all = false, shown = null, paint = () => {};
  const may = () => inApp && projectOf(project)?.access !== "read";
  const list = () => state.tasks.get(project) ?? [];
  const change = (task, fields) => attempt(async () => {
    const res = await ask("task_update", { id: task.id, state: null, assignee: null, note: null, by: state.me.user, ...fields });
    const at = list().findIndex((t) => t.id === res.id);
    if (at >= 0) list()[at] = res;
    paint();
  })();
  // Moving a task must not take it away from its agent.
  // Whoever starts a free one does it.
  const move = (task, to) => task.state !== to && change(task, { state: to, assignee: task.assignee ?? (to === "doing" ? state.me.user : "") });
  const add = attempt(async (e) => {
    e.preventDefault();
    const input = e.target.querySelector("input"), title = input.value.trim();
    if (!title) return;
    input.value = "";
    const task = await ask("task_add", { project, title, body: "", by: state.me.user, assignee: null, git: {} });
    if (!list().some((t) => t.id === task.id)) state.tasks.set(project, [...list(), task]);
    paint();
  });

  function open(id) {
    if (shown === id || !list().some((t) => t.id === id)) return;
    shown = id;
    let comment = "";
    dialog(`Aufgabe #${id}`, (_, redraw) => {
      const task = list().find((t) => t.id === id);
      if (!task) return h("p", {}, "Diese Aufgabe gibt es nicht mehr.");
      const { text, notes } = split(task.body), context = links(project, "");
      const act = (fields) => async () => { await change(task, fields); redraw(); };
      const hands = [...new Set([state.me.user, ...activeAgents(project).map((a) => a.handle), ...(projectOf(project)?.members.map((m) => m[0]) ?? []), task.assignee])].filter(Boolean);
      return h("div", { class: "task" }, h("h1", {}, task.title), h("div", { class: "task-facts" },
        h("div", {}, h("h4", {}, "Stand"), may() ? h("select", { "aria-label": "Stand", value: task.state, onchange: (e) => act({ state: e.target.value, assignee: task.assignee ?? "" })() }, Object.entries(STATES).map(([v, t]) => h("option", { value: v, selected: v === task.state }, t))) : h("span", { class: `state ${task.state}` }, STATES[task.state])),
        h("div", {}, h("h4", {}, "Wer macht das?"), may() ? h("select", { "aria-label": "Zuständig", value: task.assignee ?? "", onchange: (e) => act({ assignee: e.target.value })() }, h("option", { value: "" }, "niemand"), hands.map((x) => h("option", { value: x, selected: x === task.assignee }, who(x).kind ? `${who(x).name} (${who(x).person})` : who(x).name)))
          : task.assignee ? h("span", { class: "byline" }, avatar(task.assignee, 24), name(task.assignee)) : "niemand"),
        h("div", {}, h("h4", {}, "Geändert"), stamp(task.updated))),
      text ? markdown(text, context) : "",
      notes.length ? h("ol", { class: "timeline" }, notes.map((n) => h("li", {}, avatar(n.by, 30), h("div", { class: "grow" }, h("p", {}, name(n.by)), markdown(n.text, context))))) : text ? "" : h("p", { class: "weak" }, "Noch keine Einzelheiten."),
      may() ? h("form", { class: "comment", onsubmit: (e) => { e.preventDefault(); if (!comment.trim()) return; const note = comment; comment = ""; e.target.reset(); act({ note })(); } }, avatar(state.me.user, 30), h("input", { placeholder: "Etwas dazu schreiben …", "aria-label": "Notiz zur Aufgabe", oninput: (e) => { comment = e.target.value; } }), button("", null, { icon: "send", title: "Hinzufügen", kind: "primary round", type: "submit" })) : "");
    }, {
      closed() {
        shown = null;
        if (location.hash.startsWith(`#/p/${project}/aufgaben/`)) history.replaceState(null, "", `#/p/${project}/aufgaben`);
      },
    });
  }

  const card = (task) => {
    const { text, notes } = split(task.body), last = notes.at(-1);
    return h("article", {
      class: `card task-card ${task.state}`, key: task.id, draggable: may() ? "true" : null, tabindex: 0, role: "button",
      onclick: () => open(task.id), onkeydown: (e) => { if (e.key === "Enter") open(task.id); },
      ondragstart: (e) => { e.dataTransfer.setData("text/plain", String(task.id)); e.dataTransfer.effectAllowed = "move"; e.currentTarget.classList.add("dragged"); },
      ondragend: (e) => { e.currentTarget.classList.remove("dragged"); over = null; paint(); },
    }, h("h3", {}, task.title), last ? h("p", { class: "last" }, excerpt(last.text, 110)) : text ? h("p", { class: "last" }, excerpt(text, 110)) : "",
    task.state !== "blocked" && stuck(task) ? h("p", { class: "late" }, icon("alert", 13), stuck(task)) : "",
    h("footer", {}, task.assignee ? [avatar(task.assignee, 24, state.agents.find((a) => a.handle === task.assignee && a.state !== "gone") ?? {}), name(task.assignee)] : h("span", { class: "weak" }, task.state === "done" ? "" : "frei"), h("span", { class: "grow" }), notes.length > 1 ? h("span", { class: "weak" }, icon("chat", 13), notes.length) : "", h("small", {}, ago(task.updated))));
  };

  const deal = attempt(async (e) => {
    await ask("project_deal", { project, on: e.target.checked });
    toast(e.target.checked ? "Freie Aufgaben gehen jetzt von selbst an deine Agents." : "Freie Aufgaben bleiben liegen, bis sie jemand nimmt.");
  });
  const column = ([id, title]) => {
    const own = list().filter((t) => t.state === id).sort((a, b) => b.updated - a.updated), some = id === "done" && !all ? own.slice(0, 8) : own;
    return h("section", {
      class: `column ${id}${over === id ? " over" : ""}`, key: id, "aria-label": title,
      ondragover: (e) => { if (!may()) return; e.preventDefault(); if (over !== id) { over = id; paint(); } },
      ondragleave: (e) => { if (!e.currentTarget.contains(e.relatedTarget) && over === id) { over = null; paint(); } },
      ondrop: (e) => { e.preventDefault(); over = null; const task = list().find((t) => t.id === Number(e.dataTransfer.getData("text/plain"))); if (task) move(task, id); paint(); },
    }, h("header", {}, h("i", { class: `dot ${id}` }), h("h2", {}, title), h("span", { class: "weak" }, own.length), h("span", { class: "grow" }), id === "open" && may() ? button("", () => { adding = !adding; paint(); if (adding) document.querySelector(".add input")?.focus(); }, { icon: "plus", title: "Neue Aufgabe", kind: "quiet" }) : ""),
    id === "open" && adding ? h("form", { class: "add card", onsubmit: add }, h("input", { placeholder: "Was ist zu tun? Enter legt an", "aria-label": "Neue Aufgabe", maxlength: 200, onkeydown: (e) => { if (e.key === "Escape") { adding = false; paint(); } } })) : "",
    id === "open" && projectOf(project)?.deal !== undefined ? h("label", { class: "check deal", title: "Nach zwei Minuten bekommt ein freier Agent von dir die Aufgabe und wird geweckt. Agents von anderen bekommen sie nie von selbst." },
      h("input", { type: "checkbox", checked: projectOf(project).deal, disabled: !may(), onchange: deal }), "Von selbst verteilen") : "",
    h("div", { class: "column-list" }, some.map(card), some.length < own.length ? button(`${own.length - some.length} ältere zeigen`, () => { all = true; paint(); }, { kind: "link" }) : "", own.length ? "" : h("p", { class: "hollow" }, { open: "Nichts offen", doing: "Gerade macht niemand etwas", blocked: "Nichts hängt fest", done: "Noch nichts fertig" }[id])));
  };

  /// An address can name a task before the tasks have arrived.
  let wanted = Number(rest[0]) || null;
  function openWanted() {
    if (!wanted || !list().some((t) => t.id === wanted)) return;
    const id = wanted;
    wanted = null;
    queueMicrotask(() => open(id));
  }
  return {
    title: "Aufgaben",
    full: true,
    paints: (run) => { paint = run; },
    move(params) {
      wanted = Number(params.rest[0]) || null;
      return true;
    },
    render: () => (openWanted(), list().length || may() ? h("div", { class: "board" }, Object.entries(STATES).map(column))
      : h("div", { class: "centre" }, empty("tasks", "Noch keine Aufgaben", "Agents legen sie an, sobald sie mit der Arbeit beginnen."))),
  };
}

