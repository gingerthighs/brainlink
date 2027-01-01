// The first page: what goes on, and what waits for a person.

import { ago, capital, day, excerpt, h, mood, noteName, plural, stamp, tone, who } from "./core.js";
import { activeAgents, isOnline, state, stuck, waiting } from "./store.js";
import { avatar, bars, button, empty, icon, progress, stack, tile } from "./parts.js";
import { address } from "./notes.js";
import { emblem, skyPreview } from "./map.js";
import { invite, newProject } from "./people.js";

const greeting = () => {
  const hour = new Date().getHours();
  return hour < 5 ? "Gute Nacht" : hour < 11 ? "Guten Morgen" : hour < 18 ? "Guten Tag" : "Guten Abend";
};

/// One sentence that says it all.
function summary() {
  const working = state.agents.filter((a) => a.state === "working").length, idle = activeAgents().filter((a) => a.state !== "working" && !a.deaf).length, wait = waiting().length;
  const now = working ? `${plural(working, "Agent arbeitet", "Agents arbeiten")} gerade${idle ? `, ${idle === 1 ? "einer ist" : `${idle} sind`} bereit` : ""}.`
    : idle ? `${plural(idle, "Agent ist", "Agents sind")} bereit.` : isOnline() ? "Gerade ist kein Agent unterwegs." : "Ohne Verbindung siehst du den letzten Stand.";
  return [now, " ", wait ? h("b", {}, wait === 1 ? "Eine Sache wartet auf dich." : `${wait} Dinge warten auf dich.`) : "Nichts wartet auf dich."];
}

/// A stuck task, or a message for the reader.
export function waitingRow({ task, message }) {
  if (message) {
    const group = message.conv.startsWith("#"), to = group ? `#/p/${message.conv.slice(1).split("/")[0]}/chat/${message.conv.split("/").slice(1).join("/")}` : `#/privat/${encodeURIComponent(message.conv)}`;
    return h("a", { class: "wait", href: to, key: message.id }, avatar(message.from, 36), h("div", { class: "grow" },
      h("b", {}, `${who(message.from).name} ${group ? "erwähnt dich" : "schreibt dir"}`), h("p", {}, excerpt(message.body, 160))), h("span", { class: "weak" }, ago(message.at)), icon("right", 16));
  }
  return h("a", { class: "wait", href: `#/p/${task.project}/aufgaben/${task.id}`, key: `task-${task.id}` }, h("span", { class: "sign" }, icon("alert", 18)), h("div", { class: "grow" },
    h("b", {}, task.title), h("p", {}, stuck(task))), task.assignee ? avatar(task.assignee, 26) : "", h("span", { class: "weak" }, state.projects.find((p) => p.id === task.project)?.name), icon("right", 16));
}

export function agentCard(a) {
  const w = who(a.handle), files = (state.claims.get(a.project) ?? []).filter((c) => c.by === a.handle);
  return h("article", { class: `card agent-card ${a.state}`, key: a.handle }, h("header", {}, avatar(a.handle, 42, a),
    h("div", { class: "grow" }, h("h3", {}, w.name), h("p", { class: "weak" }, `${w.program} von ${w.person} · ${a.device}`)), h("span", { class: `state ${a.state}`, title: mood(a)[1] }, mood(a)[0])),
  h("p", { class: "doing" }, a.note ? a.note.replace(/^#\d+ /, "") : a.state === "working" ? "Ist bei der Arbeit." : "Wartet auf die nächste Aufgabe."),
  h("footer", {}, h("a", { class: "chip", href: `#/p/${a.project}` }, h("i", { class: "dot", style: { background: tone(a.project)["--a"] } }), state.projects.find((p) => p.id === a.project)?.name ?? a.project),
    a.git?.branch ? h("span", { class: "chip" }, icon("branch", 13), a.git.branch) : "", files.length ? h("span", { class: "chip", title: files.map((f) => f.path).join("\n") }, icon("lock", 13), plural(files.length, "Datei", "Dateien")) : ""));
}

export function projectCard(p) {
  const beat = state.beats.get(p.id), people = p.members.map(([n]) => ({ name: n, online: state.people.find((x) => x.name === n)?.online }));
  const working = state.agents.filter((a) => a.project === p.id && a.state === "working").length;
  return h("a", { class: "card link project-card", href: `#/p/${p.id}`, key: p.id }, emblem(p.id), h("div", { class: "project-card-body" },
    h("header", {}, tile(p, 38), h("div", { class: "grow" }, h("h3", {}, p.name || p.id), h("p", { class: "weak" }, beat?.last ? `zuletzt ${ago(beat.last)}` : "noch still")),
      working ? h("span", { class: "state working" }, working === 1 ? "1 aktiv" : `${working} aktiv`) : ""),
    beat ? [progress(beat.tasks), h("div", { class: "figures" }, h("span", {}, h("b", {}, beat.tasks[3]), ` von ${beat.tasks.reduce((a, b) => a + b, 0)} Aufgaben fertig`), h("span", {}, h("b", {}, beat.notes), beat.notes === 1 ? " Notiz" : " Notizen"))] : "",
    h("footer", {}, people.length ? stack(people, 28) : h("span", { class: "weak" }, "Noch niemand dabei"), h("span", { class: "grow" }), beat ? bars(beat.days) : "")));
}

const noteTitle = (m) => state.graph.nodes.find((n) => n.project === m.project && n.path === m.path)?.title ?? noteName(m.path);

/// The newest words of every group chat.
function talk() {
  const last = [...state.chats.values()].filter((m) => m.conv.startsWith("#")).sort((a, b) => b.seq - a.seq).slice(0, 5);
  return last.length ? h("section", { class: "card" }, h("h2", {}, "Aus den Chats"), h("div", { class: "talk" }, last.map((m) => {
    const [project, topic] = m.conv.slice(1).split("/");
    return h("a", { class: "say", href: `#/p/${project}/chat${topic ? `/${topic}` : ""}`, key: m.conv }, avatar(m.from, 32), h("div", { class: "grow" },
      h("header", {}, h("b", {}, who(m.from).name), h("small", {}, `${state.projects.find((p) => p.id === project)?.name ?? project}${topic ? `, ${capital(topic)}` : ""}`), h("span", { class: "grow" }), h("small", {}, ago(m.at))), h("p", {}, excerpt(m.body, 130))));
  }))) : "";
}

/// Moments of the same person about the same kind of thing become one line.
export function timeline(moments, withProject = true) {
  const groups = [];
  for (const m of moments) {
    const last = groups.at(-1);
    const same = last && last.by === m.by && last.project === m.project && last.what === m.what && m.what === "note" && !m.deleted && !last.list[0].deleted && last.at - m.at < 36e5;
    if (same) {
      if (!last.list.some((x) => x.path === m.path)) last.list.push(m);
    } else groups.push({ ...m, list: [m] });
  }
  let today = "";
  return h("ol", { class: "timeline" }, groups.slice(0, 14).map((g) => {
    const label = day(g.at), head = label !== today && (today = label), w = who(g.by), note = (m) => h("a", { class: "ref", href: address(m.project, m.path) }, noteTitle(m));
    const hand = g.what === "note" && g.list.every((m) => m.path.startsWith("handoff/"));
    const text = g.what === "task" ? [{ open: "hat notiert: ", doing: "arbeitet an ", blocked: "kommt nicht weiter bei ", done: "ist fertig mit " }[g.state], h("a", { class: "ref", href: `#/p/${g.project}/aufgaben/${g.id}` }, g.title)]
      : g.deleted ? ["hat ", h("span", {}, noteName(g.path)), " gelöscht"]
        : hand ? ["hat eine ", h("a", { class: "ref", href: address(g.project, g.path) }, "Übergabe"), " geschrieben"]
          : ["hat ", g.list.slice(0, 3).map((m, i) => [i ? ", " : "", note(m)]), g.list.length > 3 ? ` und ${g.list.length - 3} weitere` : "", g.list.every((m) => m.new) ? " angelegt" : " bearbeitet"];
    return [head ? h("li", { class: "day" }, label) : "", h("li", {}, avatar(g.by, 30), h("div", { class: "grow" }, h("p", {}, h("b", {}, w.name), w.kind ? h("span", { class: "weak" }, ` (${w.person}) `) : " ", text),
      h("small", {}, stamp(g.at), withProject ? ` · ${state.projects.find((p) => p.id === g.project)?.name ?? g.project}` : "")))];
  }));
}

export function homeView() {
  return {
    title: "Start",
    render() {
      const wait = waiting(), agents = activeAgents().sort((a, b) => (b.state === "working") - (a.state === "working")), me = state.me.user;
      const fresh = !state.projects.length, busy = agents.filter((a) => a.state === "working"), ready = agents.filter((a) => a.state !== "working");
      return h("div", { class: "page home" },
        h("section", { class: "hero" }, state.graph.nodes.length ? skyPreview(null, 0.68) : "",
          h("div", { class: "hero-text" }, h("h1", {}, me ? `${greeting()}, ${capital(me)}.` : `${greeting()}.`), h("p", { class: "lead" }, summary()),
            h("div", { class: "actions" }, state.projects.length ? button("Karte öffnen", () => { location.hash = "#/karte"; }, { icon: "map", kind: "primary" }) : button("Erstes Projekt anlegen", newProject, { icon: "plus", kind: "primary" }),
              state.me.owner ? button("Jemanden einladen", () => invite(), { icon: "invite" }) : ""))),
        wait.length ? h("section", {}, h("h2", {}, "Wartet auf dich"), h("div", { class: "card list" }, wait.slice(0, 6).map(waitingRow))) : "",
        agents.length ? h("section", {}, h("h2", {}, "Gerade dabei"), busy.length ? h("div", { class: "grid agents" }, busy.slice(0, 9).map(agentCard)) : "",
          [["Bereit:", ready.filter((a) => !a.deaf)], ["Schläft bis zur nächsten Eingabe:", ready.filter((a) => a.deaf)]].map(([label, list]) => list.length ? h("p", { class: "ready", key: label }, h("span", { class: "weak" }, label),
            list.slice(0, 12).map((a) => h("a", { class: "pill", href: `#/p/${a.project}`, title: `${who(a.handle).program} auf ${a.device}, ${a.project}. ${mood(a)[1]}`, key: a.handle }, avatar(a.handle, 22), h("b", {}, who(a.handle).name), h("span", {}, who(a.handle).person)))) : "")) : "",
        h("section", {}, h("header", { class: "section-head" }, h("h2", {}, "Projekte"), button("Neues Projekt", newProject, { icon: "plus" })),
          fresh ? h("div", { class: "card" }, empty("folder", "Noch kein Projekt", "Ein Projekt verbindet die Ordner, Notizen und Aufgaben, an denen ihr gemeinsam arbeitet.")) : h("div", { class: "grid projects" }, state.projects.map(projectCard))),
        state.moments.length ? h("div", { class: "columns" }, h("section", { class: "card" }, h("h2", {}, "Was zuletzt passiert ist"), timeline(state.moments)), talk()) : "");
    },
  };
}
