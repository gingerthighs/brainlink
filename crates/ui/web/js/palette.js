// Ctrl+K: jump to anything by typing a part of its name.

import { ask, inApp } from "./api.js";
import { capital, excerpt, h, render, who } from "./core.js";
import { activeAgents, mayEdit, project as projectOf, state } from "./store.js";
import { avatar, goto, icon, tile, STATES } from "./parts.js";
import { address, hitTitle, newNote } from "./notes.js";
import { invite, newProject } from "./people.js";
import { newPrivate, privateAddress } from "./chat.js";
import { newProposal } from "./proposals.js";

/// How well `text` fits: whole beginnings first, then parts, then letters in order.
function fit(text, query) {
  text = text.toLowerCase();
  const at = text.indexOf(query);
  if (at === 0) return 4;
  if (at > 0) return /[\s/_-]/.test(text[at - 1]) ? 3 : 2;
  let i = 0;
  for (const c of text) if (c === query[i]) i++;
  return i === query.length && query.length > 2 ? 0.5 : 0;
}

function everything(here) {
  const p = here && projectOf(here), out = [];
  const add = (group, label, sub, sign, run) => out.push({ group, label, sub, sign, run: typeof run === "string" ? () => goto(run) : run });
  if (p) {
    for (const [text, sign, path] of [["Overview", "home", ""], ["Chat", "chat", "/chat"], ["Notes", "notes", "/notes"], ["Map", "map", "/map"], ["Tasks", "tasks", "/tasks"], ["Proposals", "bulb", "/proposals"]]) {
      add("Here", text, p.name, icon(sign), `#/p/${here}${path}`);
    }
    if (mayEdit(p)) {
      add("Here", "New note", p.name, icon("plus"), () => newNote(here));
      add("Here", "Suggest something", p.name, icon("plus"), () => newProposal(here));
    }
  }
  for (const x of state.projects) add("Projects", x.name || x.id, "", tile(x, 24), `#/p/${x.id}`);
  for (const x of state.people) add("People", capital(x.name), x.online ? "online" : "", avatar(x.name, 24, x), `#/team/${x.name}`);
  for (const a of activeAgents()) add("Agents", `${who(a.handle).name} of ${who(a.handle).person}`, a.note ?? "", avatar(a.handle, 24, a), inApp ? privateAddress(a.handle) : `#/p/${a.project}`);
  for (const n of state.graph.nodes) add("Notes", n.title, `${projectOf(n.project)?.name ?? n.project} · ${n.path}`, icon("notes"), address(n.project, n.path));
  for (const t of [...state.tasks.values()].flat()) add("Tasks", t.title, `#${t.id} · ${STATES[t.state]}`, icon("tasks"), `#/p/${t.project}/tasks/${t.id}`);
  for (const x of [...state.proposals.values()].flat()) add("Proposals", x.title, x.state, icon("bulb"), `#/p/${x.project}/proposals/${x.id}`);
  add("Actions", "Map of all notes", "", icon("map"), "#/map");
  add("Actions", "New project", "", icon("plus"), newProject);
  add("Actions", "Invite someone", "", icon("invite"), () => invite(here));
  if (inApp) add("Actions", "Private message", "", icon("chat"), newPrivate);
  add("Actions", "Settings", "", icon("gear"), "#/settings");
  return out;
}

export function openPalette(here) {
  if (document.querySelector("dialog[open]")) return;
  const all = everything(here), list = h("div", { class: "found", role: "listbox", id: "found" });
  let at = 0, shown = [], meaning = [], timer, query = "";
  const input = h("input", { type: "text", role: "combobox", "aria-expanded": "true", "aria-controls": "found", "aria-label": "Search or jump", placeholder: "Search or jump…", oninput: (e) => search(e.target.value) });
  const box = h("dialog", { class: "palette", "aria-label": "Quick search" }, h("label", { class: "palette-top" }, icon("search", 20), input, h("kbd", {}, "Esc")), list);
  const choose = (item) => { box.close(); item.run(); };

  function search(text) {
    query = text.trim().toLowerCase();
    at = 0;
    meaning = [];
    clearTimeout(timer);
    if (query.length > 2) {
      timer = setTimeout(async () => {
        const asked = query, places = here ? [here] : state.projects.map((p) => p.id);
        const found = await Promise.all(places.slice(0, 8).map((project) => ask("search", { project, query: text, limit: 5 }).then((r) => r.hits.map((x) => ({ ...x, project })), () => [])));
        if (asked !== query) return;
        meaning = found.flat().filter((x) => x.score >= 0.2).sort((a, b) => b.score - a.score).slice(0, 5)
          .map((x) => ({ group: "Found in notes", label: hitTitle(x.project, x), sub: excerpt(x.snippet, 90), sign: icon("spark"), run: () => goto(address(x.project, x.path)) }));
        paint();
      }, 200);
    }
    paint();
  }
  function paint() {
    const hits = query ? all.map((x) => [Math.max(fit(x.label, query), fit(x.sub, query) * 0.6), x]).filter(([n]) => n).sort(([a], [b]) => b - a).slice(0, 14).map(([, x]) => x)
      : all.filter((x) => !["Notes", "Tasks", "Proposals"].includes(x.group)).slice(0, 16);
    const groups = [...new Set(hits.map((x) => x.group))];
    shown = [...groups.flatMap((g) => hits.filter((x) => x.group === g)), ...meaning];
    at = Math.min(at, Math.max(0, shown.length - 1));
    let group = "";
    render(list, shown.length ? shown.map((x, i) => [x.group !== group ? h("h4", {}, group = x.group) : "",
      h("button", { type: "button", role: "option", id: `found-${i}`, "aria-selected": String(i === at), tabindex: -1, onclick: () => choose(x), onpointermove: () => { if (at !== i) { at = i; paint(); } } },
        h("span", { class: "found-sign" }, x.sign.cloneNode(true)), h("b", {}, x.label), h("small", {}, x.sub))]) : h("p", { class: "weak pad" }, "Nothing found."));
    input.setAttribute("aria-activedescendant", `found-${at}`);
  }
  box.addEventListener("keydown", (e) => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (step) {
      e.preventDefault();
      at = (at + step + shown.length) % Math.max(1, shown.length);
      paint();
      list.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter" && shown[at]) {
      e.preventDefault();
      choose(shown[at]);
    }
  });
  box.addEventListener("close", () => { clearTimeout(timer); box.remove(); });
  box.addEventListener("pointerdown", (e) => { if (e.target === box) box.close(); });
  document.body.append(box);
  paint();
  box.showModal();
  input.focus();
}
