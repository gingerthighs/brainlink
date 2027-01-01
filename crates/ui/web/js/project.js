// The overview of one project.

import { ask, inApp, local } from "./api.js";
import { ago, h, markdown, mood, plural, stamp, tone, who } from "./core.js";
import { activeAgents, load, mayEdit, mayManage, project as projectOf, state, stuck as stuckTask } from "./store.js";
import { attempt, avatar, button, confirm, empty, goto, icon, menu, name, progress, snippet, STATES, toast } from "./parts.js";
import { address, links, newNote, readNote } from "./notes.js";
import { skyPreview } from "./map.js";
import { timeline, waitingRow } from "./home.js";
import { invite, rights } from "./people.js";

/// Connects a folder on this PC, chosen in the usual window.
export const linkFolder = (project) => attempt(async () => {
  const { path } = await local("pick_folder");
  if (!path) return;
  await local("link", { cwd: path, project, create: false });
  toast("Verbunden. Agents in diesem Ordner gehören jetzt zum Projekt.");
  await load();
});

/// What is connected already: folders on this PC, and repositories by their
/// remote, wherever they are.
const connected = (p) => [
  ...(state.me.folders ?? []).filter(([, id]) => id === p.id).map(([path]) => path),
  ...(p.keys ?? []).map((key) => (key.startsWith("remote:") ? key.slice(7) : "ein Git-Repository ohne Remote")),
];

function folderStep(p) {
  const all = connected(p), more = all.length - 3;
  if (!all.length) return h("li", {}, h("b", {}, "Ordner verbinden"), h("p", {}, inApp ? "Wähle den Ordner, in dem eure Agents arbeiten. Auf anderen PCs wird er am Git-Remote erkannt." : "Auf dem PC, im Ordner des Projekts:"),
    inApp ? button("Ordner wählen", linkFolder(p.id), { icon: "folder", kind: "primary" }) : snippet(`brainlink link ${p.id}`));
  return h("li", { class: "finished" }, h("b", {}, all.length > 1 ? "Ordner sind verbunden" : "Ordner ist verbunden"), all.slice(0, 3).map((folder) => h("p", { class: "folder" }, folder)), more > 0 ? h("p", {}, `und ${more} weitere`) : "",
    inApp ? button("Weiteren Ordner wählen", linkFolder(p.id), { icon: "folder" }) : "");
}

export const projectMenu = (p) => (event) => menu(event, [
  inApp && { icon: "folder", label: "Ordner verbinden …", run: linkFolder(p.id) },
  inApp && { icon: "external", label: "Notizen im Dateimanager", run: attempt(() => local("open", { project: p.id })) },
  mayManage(p) && { icon: "shield", label: "Mitglieder und Rechte", run: () => rights(p.id) },
  mayManage(p) && { icon: "trash", label: "Projekt löschen", danger: true, run: () => confirm(`„${p.name}“ löschen?`,
    "Notizen, Chat und Aufgaben verschwinden auf dem Server, für alle. Das lässt sich nicht rückgängig machen. Auf den PCs bleibt eine Kopie der Notizen im Ordner „.removed“.", "Endgültig löschen", async () => {
      await ask("project_delete", { project: p.id });
      toast("Projekt gelöscht");
      goto("#/");
      await load();
    }) },
]);

export function projectView({ project }) {
  let handoff = null, paint = () => {};
  const latest = () => state.graph.nodes.filter((n) => n.project === project && n.path.startsWith("handoff/")).sort((a, b) => b.updated - a.updated)[0];
  async function load() {
    const node = latest();
    if (!node) return;
    const note = await readNote(project, node.path).catch(() => null);
    if (note) { handoff = { ...note, path: node.path }; paint(); }
  }
  load();
  return {
    title: projectOf(project)?.name ?? project,
    paints: (run) => { paint = run; },
    hear(event) { if (event.what === "graph") load(); },
    render() {
      const p = projectOf(project);
      if (!p) return h("div", { class: "centre" }, empty("folder", "Dieses Projekt gibt es nicht", "Es wurde gelöscht, oder du bist kein Mitglied mehr.", button("Zur Startseite", () => goto("#/"))));
      const tasks = state.tasks.get(project) ?? [], count = ["open", "doing", "blocked", "done"].map((s) => tasks.filter((t) => t.state === s).length);
      const stuck = tasks.filter(stuckTask), now = tasks.filter((t) => t.state === "doing"), next = tasks.filter((t) => t.state === "open");
      const agents = activeAgents(project), notes = state.graph.nodes.filter((n) => n.project === project), claims = state.claims.get(project) ?? [];
      const people = p.members.map(([user]) => state.people.find((x) => x.name === user) ?? { name: user });
      const mine = (t) => h("a", { class: "line task-line", href: `#/p/${project}/aufgaben/${t.id}` }, t.assignee ? avatar(t.assignee, 24) : h("span", { class: "avatar none", style: { "--size": "24px" } }), h("span", { class: "grow" }, t.title), h("small", {}, ago(t.updated)));
      const untouched = !notes.length && !tasks.length;
      const moments = state.moments.filter((m) => m.project === project);
      return h("div", { class: "page project", style: tone(project) },
        untouched ? h("section", { class: "card start" }, h("h2", {}, "So geht es los"), h("ol", { class: "steps" },
          folderStep(p),
          h("li", {}, h("b", {}, "Leute dazuholen"), h("p", {}, "Jeder bekommt einen eigenen Zugang."), mayManage(p) ? button("Einladen", () => invite(project), { icon: "invite" }) : ""),
          h("li", {}, h("b", {}, "Agent starten"), h("p", {}, "Er meldet sich von selbst an und schreibt ab jetzt hier mit.")))) : "",
        stuck.length ? h("section", {}, h("div", { class: "card list" }, stuck.map((task) => waitingRow({ task })))) : "",
        h("div", { class: "columns" }, h("div", { class: "main-column" },
          h("section", { class: "card" }, h("header", { class: "section-head" }, h("h2", {}, "Aufgaben"), h("a", { class: "more", href: `#/p/${project}/aufgaben` }, "Alle ansehen", icon("right", 15))),
            progress(count), h("div", { class: "figures wide" }, Object.entries(STATES).map(([id, label], i) => h("span", {}, h("i", { class: `dot ${id}` }), h("b", {}, count[i]), ` ${label.toLowerCase()}`))),
            now.length ? h("div", { class: "lines" }, now.slice(0, 5).map(mine)) : next.length ? [h("h4", {}, "Als Nächstes"), h("div", { class: "lines" }, next.slice(0, 4).map(mine))] : h("p", { class: "weak" }, "Gerade ist nichts in Arbeit.")),
          handoff ? h("section", { class: "card" }, h("header", { class: "section-head" }, h("h2", {}, "Letzte Übergabe"), h("a", { class: "more", href: address(project, handoff.path) }, "Öffnen", icon("right", 15))),
            h("div", { class: "byline" }, avatar(handoff.by, 26), name(handoff.by), stamp(handoff.updated)), h("div", { class: "clamp" }, markdown(lastPart(handoff.content), links(project, handoff.path)))) : "",
          moments.length ? h("section", { class: "card" }, h("h2", {}, "Verlauf"), timeline(moments, false)) : ""),
        h("div", { class: "side-column" },
          h("section", { class: "card sky-card" }, notes.length ? skyPreview(project) : empty("map", "Karte", "Erscheint mit der ersten Notiz."), notes.length ? h("a", { class: "sky-label", href: `#/p/${project}/karte` }, h("b", {}, plural(notes.length, "Notiz", "Notizen")), icon("right", 15)) : ""),
          h("section", { class: "card" }, h("header", { class: "section-head" }, h("h2", {}, "Dabei"), mayManage(p) ? button("Einladen", () => invite(project), { icon: "invite", kind: "small" }) : ""),
            people.length ? people.map((x) => h("div", { class: "member" }, h("a", { class: "line", href: `#/team/${x.name}` }, avatar(x.name, 34, x), h("span", { class: "grow" }, h("b", {}, who(x.name).name), h("small", {}, x.online ? "online" : x.seen ? `zuletzt ${ago(x.seen)}` : "noch nicht da"))),
              agents.filter((a) => who(a.handle).user === x.name).map((a) => h("div", { class: "line sub", title: a.note || mood(a)[1] }, avatar(a.handle, 24, a), h("span", { class: "grow" }, h("b", {}, who(a.handle).name), h("small", {}, a.note?.replace(/^#\d+ /, "") || mood(a)[0])))))) : h("p", { class: "weak" }, "Noch niemand. Lade jemanden ein.")),
          claims.length ? h("section", { class: "card" }, h("h2", {}, "Gerade reserviert"), h("p", { class: "weak" }, "Andere Agents lassen diese Dateien in Ruhe."), claims.map((c) => h("div", { class: "line", title: c.reason }, avatar(c.by, 22), h("code", { class: "grow" }, c.path), h("small", {}, `noch ${Math.max(1, Math.round((c.expires - Date.now()) / 60000))} Min.`)))) : "",
          mayEdit(p) ? button("Neue Notiz", () => newNote(project), { icon: "plus" }) : "")));
    },
  };
}

/// Handoffs of a day share a note, the newest is at the end.
function lastPart(text) {
  const parts = text.split(/\n(?=## )/);
  // Who and when stands above it already.
  return parts.at(-1).replace(/^#+ .*\n+/, "");
}
