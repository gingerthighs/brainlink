// Reading, writing and finding notes.

import { ask, inApp, local } from "./api.js";
import { ago, day, excerpt, h, markdown, noteName, slug, stamp, time, who } from "./core.js";
import { isOnline, mayEdit, neighbours, project as projectOf, state } from "./store.js";
import { attempt, avatar, button, confirm, dialog, empty, goto, icon, menu, name, toast } from "./parts.js";

export const address = (project, path) => `#/p/${project}/notes/${path.split("/").map(encodeURIComponent).join("/")}`;

/// Finds the note a text means: by its path, or by its name alone.
export function find(project, name, from = "") {
  const wanted = name.replace(/^\.?\//, "").toLowerCase().replace(/(\.md)?$/, ".md");
  const nodes = state.graph.nodes.filter((n) => n.project === project), folder = from.toLowerCase().split("/").slice(0, -1).join("/");
  const by = (path) => nodes.find((n) => n.path.toLowerCase() === path);
  return by(folder ? `${folder}/${wanted}` : wanted) ?? by(wanted) ?? (wanted.includes("/") ? undefined : nodes.find((n) => n.path.toLowerCase().endsWith(`/${wanted}`)));
}

/// What the Markdown of this project may point to.
export const links = (project, from) => ({
  note: (name) => { const n = find(project, name, from); return n && address(project, n.path); },
  task: (id) => (state.tasks.get(project)?.some((t) => t.id === id) ? `#/p/${project}/tasks/${id}` : null),
});

/// The title of a note, and the section if something was found further down.
export function hitTitle(project, hit) {
  const title = state.graph.nodes.find((n) => n.project === project && n.path === hit.path)?.title ?? noteName(hit.path);
  return hit.heading && hit.heading !== title ? `${title} › ${hit.heading}` : title;
}

const cache = new Map();
export async function readNote(project, path, rev = null) {
  const known = state.graph.nodes.find((n) => n.project === project && n.path === path), key = `${project}/${path}/${rev ?? known?.updated}`;
  if (cache.has(key)) return cache.get(key);
  // Without a connection the copy on this PC has to do.
  const copy = async () => ({ ...await local("note_read", { project, path }), ...(known && { by: known.by }) });
  if (inApp && rev == null && !isOnline()) return copy();
  let note;
  try {
    note = await ask("note_get", { project, path, rev });
  } catch (e) {
    if (!inApp || rev != null) throw e;
    return copy();
  }
  if (cache.size > 80) cache.delete(cache.keys().next().value);
  cache.set(key, note);
  return note;
}

// --- the page ----------------------------------------------------------------------

const folded = new Set();

export function notesView({ project, rest }) {
  let path = rest.join("/"), note = null, problem = "", query = "", hits = null, edit = null, versions = null, paint = () => {}, searching;

  async function load(quietly) {
    if (!path) return;
    const wanted = path;
    if (!quietly) { note = null; versions = null; problem = ""; }
    try {
      const fresh = await readNote(project, path);
      if (path !== wanted) return;
      if (edit && note && fresh.content !== note.content) edit.clash = fresh.content;
      note = fresh;
    } catch (e) {
      if (path === wanted) problem = e.message;
    }
    paint();
    const res = await ask("note_history", { project, path: wanted }).catch(() => null);
    if (path === wanted && res) { versions = res.notes; paint(); }
  }

  function search(text) {
    query = text;
    clearTimeout(searching);
    if (query.trim().length < 2) { hits = null; return paint(); }
    searching = setTimeout(async () => {
      const wanted = query, res = await ask("search", { project, query, limit: 20 }).catch(() => ({ hits: [] }));
      if (query === wanted) { hits = res.hits; paint(); }
    }, 180);
    paint();
  }

  const save = attempt(async () => {
    if (!edit) return;
    await local("note_write", { project, path, content: edit.text });
    note = { ...note, content: edit.text, by: state.me.user, updated: Date.now() };
    edit = null;
    toast("Saved");
    paint();
  });
  const startEdit = () => { edit = { text: note.content }; paint(); };
  const stopEdit = () => {
    const stop = () => { edit = null; paint(); };
    edit.text === note.content ? stop() : confirm("Discard the changes?", "What you just wrote will be lost.", "Discard", stop);
  };

  // --- left: the tree ---

  function tree() {
    const all = state.graph.nodes.filter((n) => n.project === project), folders = new Map([["", []]]);
    for (const n of all) {
      const folder = n.path.split("/").slice(0, -1).join("/");
      folders.set(folder, [...(folders.get(folder) ?? []), n]);
    }
    const row = (n) => h("a", { class: "line", href: address(project, n.path), "aria-current": n.path === path ? "page" : null, title: n.path },
      icon("notes", 15), h("span", { class: "grow" }, noteName(n.path)), Date.now() - n.updated < 36e5 ? h("i", { class: "dot live", title: `changed ${ago(n.updated)}` }) : "");
    return [...folders].sort(([a], [b]) => a.localeCompare(b, "en")).map(([folder, list]) => {
      if (!folder) return list.map(row);
      const key = `${project}/${folder}`, open = !folded.has(key);
      return [h("button", { type: "button", class: "fold", "aria-expanded": String(open), onclick: () => { open ? folded.add(key) : folded.delete(key); paint(); } },
        icon(open ? "down" : "right", 14), h("span", { class: "grow" }, folder), h("small", {}, list.length)), open ? h("div", { class: "folded" }, list.map(row)) : ""];
    });
  }

  function results() {
    if (!hits.length) return h("p", { class: "weak pad" }, "Nothing found.");
    return [hits[0].score < 0.25 ? h("p", { class: "weak pad" }, "Nothing fits exactly. The closest:") : "",
      hits.map((hit) => h("a", { class: "hit", href: address(project, hit.path), "aria-current": hit.path === path ? "page" : null },
        h("b", {}, hitTitle(project, hit)), h("small", {}, hit.path), h("p", {}, excerpt(hit.snippet, 90))))];
  }

  // --- right: what belongs to the note ---

  function rail() {
    const headings = [...note.content.replace(/```[\s\S]*?```/g, "").matchAll(/^(#{1,3})\s+(.*?)\s*#*$/gm)].slice(1), around = neighbours(project, path);
    const row = (n) => h("a", { class: "line", href: address(project, n.path) }, icon("notes", 15), h("span", { class: "grow" }, n.title));
    return h("aside", { class: "rail" },
      headings.length > 1 ? h("section", {}, h("h4", {}, "On this page"), headings.map((m) => h("button", {
        type: "button", class: `line deep${m[1].length}`, onclick: () => document.getElementById(`h-${slug(m[2])}`)?.scrollIntoView({ behavior: "smooth", block: "start" }),
      }, m[2].replace(/[*`]/g, "")))) : "",
      around.links.length ? h("section", {}, h("h4", {}, "Linked"), around.links.map(row)) : "",
      around.near.length ? h("section", {}, h("h4", {}, "Similar"), around.near.map(row)) : "",
      versions?.length ? h("section", {}, h("h4", {}, "History"), versions.slice(0, 5).map((v) => h("button", { type: "button", class: "line", onclick: () => history(v.rev) },
        avatar(v.by, 20), h("span", { class: "grow" }, who(v.by).name), h("small", {}, ago(v.updated)))),
      versions.length > 5 ? button(`All ${versions.length} versions`, () => history(), { kind: "link" }) : "") : "");
  }

  function history(rev) {
    let at = versions.find((v) => v.rev === rev) ?? versions[0], view = null, started = false;
    dialog(`History of ${noteName(path)}`, (close, redraw) => {
      const show = async (v) => {
        at = v;
        view = null;
        redraw();
        const before = versions[versions.indexOf(v) + 1];
        const [now, old] = await Promise.all([readNote(project, path, v.rev), before ? readNote(project, path, before.rev) : { content: "" }]);
        if (at === v) { view = { now: now.content, lines: difference(old.content, now.content) }; redraw(); }
      };
      if (!started) { started = true; queueMicrotask(() => show(at)); }
      return h("div", { class: "versions" }, h("div", { class: "versions-list" }, versions.map((v) => h("button", { type: "button", class: "line", "aria-current": v === at ? "true" : null, onclick: () => show(v) },
        avatar(v.by, 26), h("span", { class: "grow" }, h("b", {}, who(v.by).name), h("small", {}, `${day(v.updated)}, ${time(v.updated)}`))))),
      h("div", { class: "versions-text" }, view ? h("pre", { class: "diff" }, view.lines.map(([sign, line]) => h("span", { class: { "+": "plus", "-": "minus" }[sign] ?? "" }, line || " "))) : h("p", { class: "weak" }, "Loading…"),
        view && mayEdit(projectOf(project)) && at !== versions[0] ? h("footer", {}, button("Restore this version", attempt(async () => {
          await local("note_write", { project, path, content: view.now });
          toast("Restored");
          close();
        }), { icon: "history", kind: "primary" })) : ""));
    }, { wide: true });
  }

  const more = (event) => menu(event, [
    versions?.length && { icon: "history", label: "Show history", run: () => history() },
    { icon: "map", label: "Show on the map", run: () => goto(`#/p/${project}/map`) },
    inApp && { icon: "folder", label: "Show in the file manager", run: attempt(() => local("open", { project, path })) },
    mayEdit(projectOf(project)) && { icon: "trash", label: "Delete", danger: true, run: () => confirm("Delete the note?", `“${noteName(path)}” disappears for everyone in the project. The server keeps its history.`, "Delete", async () => {
      await local("note_delete", { project, path });
      goto(`#/p/${project}/notes`);
    }) },
  ]);

  function paper() {
    if (!path) {
      const recent = state.graph.nodes.filter((n) => n.project === project).sort((a, b) => b.updated - a.updated).slice(0, 8);
      if (!recent.length) return h("div", { class: "centre" }, empty("notes", "No notes yet", "This is where agents and people write things down: decisions, findings, handoffs."));
      return h("div", { class: "paper" }, h("h1", {}, "Changed lately"), h("div", { class: "recent" }, recent.map((n) => h("a", { class: "card link", href: address(project, n.path) },
        h("h3", {}, n.title), h("p", { class: "weak" }, n.path), h("div", { class: "byline" }, avatar(n.by, 22), name(n.by), stamp(n.updated))))));
    }
    if (problem) return h("div", { class: "centre" }, empty("notes", "There is no such note", "Maybe it was renamed or deleted.", button("All notes", () => goto(`#/p/${project}/notes`))));
    if (!note) return h("div", { class: "paper" }, h("div", { class: "skeleton" }), h("div", { class: "skeleton" }), h("div", { class: "skeleton" }));
    const folder = path.split("/").slice(0, -1), titled = /^#\s/m.test(note.content.slice(0, 400));
    const head = h("header", { class: "paper-head" }, h("div", { class: "crumbs" }, folder.map((f) => [f, icon("right", 13)]), noteName(path)),
      h("div", { class: "byline" }, note.by ? [avatar(note.by, 26), name(note.by)] : "", stamp(note.updated), note.git?.branch ? h("span", { class: "chip" }, icon("branch", 13), note.git.branch) : ""),
      h("div", { class: "actions" }, edit ? [button("Cancel", stopEdit), button("Save", save, { icon: "check", kind: "primary", title: "Ctrl+S" })]
        : [mayEdit(projectOf(project)) ? button("Edit", startEdit, { icon: "edit" }) : "", button("", more, { icon: "more", title: "More about the note", kind: "quiet" })]));
    if (edit) {
      return h("div", { class: "editor" }, head,
        edit.clash != null ? h("div", { class: "notice" }, icon("alert", 18), h("span", { class: "grow" }, "Somebody just changed this note. Saving replaces their version, which stays in the history."),
          button("Load the new version", () => { edit = null; paint(); })) : "",
        h("div", { class: "editor-sides" }, h("textarea", {
          key: "text", "aria-label": "Text of the note", spellcheck: "false", value: edit.text, autofocus: true,
          oninput: (e) => { edit.text = e.target.value; paint(); },
          onkeydown: (e) => { if ((e.ctrlKey || e.metaKey) && e.key === "s") { e.preventDefault(); save(); } },
        }), h("div", { class: "preview", key: "preview" }, markdown(edit.text, links(project, path)))));
    }
    return h("article", { class: "paper", key: path }, head, titled ? "" : h("h1", {}, noteName(path)), markdown(note.content, links(project, path)));
  }

  load();
  return {
    title: path ? noteName(path) : "Notes",
    full: true,
    paints: (run) => { paint = run; },
    move(params) {
      const next = params.rest.join("/");
      if (next === path) return true;
      if (edit && edit.text !== note?.content) { toast("Save or discard first.", true); return false; }
      path = next;
      edit = null;
      this.title = path ? noteName(path) : "Notes";
      load();
      return true;
    },
    hear(event) { if (event.what === "graph") load(true); },
    render: () => h("div", { class: `notes${path ? " reading" : ""}` }, h("aside", { class: "tree" },
      h("div", { class: "tree-top" }, h("label", { class: "search" }, icon("search", 16), h("input", { type: "search", placeholder: "Search notes", "aria-label": "Search notes", value: query, oninput: (e) => search(e.target.value) })),
        mayEdit(projectOf(project)) ? button("", () => newNote(project), { icon: "plus", title: "New note" }) : ""),
      h("div", { class: "tree-list" }, hits ? results() : tree())),
    h("div", { class: "desk" }, path ? button("All notes", () => goto(`#/p/${project}/notes`), { icon: "left", kind: "link back" }) : "", paper()), note && path && !edit ? rail() : ""),
  };
}

export function newNote(project) {
  let title = "", folder = "";
  const folders = [...new Set(state.graph.nodes.filter((n) => n.project === project && n.path.includes("/")).map((n) => n.path.split("/").slice(0, -1).join("/")))].sort();
  dialog("New note", (close) => h("form", {
    onsubmit: attempt(async (e) => {
      e.preventDefault();
      const path = `${folder ? `${folder}/` : ""}${slug(title)}.md`;
      if (!slug(title)) throw new Error("Please enter a title.");
      if (find(project, path)) throw new Error("This note already exists.");
      await local("note_write", { project, path, content: `# ${title.trim()}\n\n` });
      state.graph.nodes.push({ project, path, title: title.trim(), words: 0, created: Date.now(), updated: Date.now(), by: state.me.user });
      close();
      goto(address(project, path));
    }),
  }, h("label", {}, "Title", h("input", { required: true, maxlength: 80, oninput: (e) => { title = e.target.value; } })),
  h("label", {}, "Folder", h("input", { list: "folders", placeholder: "no folder", oninput: (e) => { folder = e.target.value.trim().replace(/^\/|\/$/g, ""); } })),
  h("datalist", { id: "folders" }, folders.map((f) => h("option", { value: f }))),
  h("footer", {}, button("Cancel", close), button("Create", null, { kind: "primary", type: "submit" }))));
}

/// Which lines came and went, for the history. Long stretches of the same are left out.
export function difference(before, after) {
  const a = before ? before.split("\n") : [], b = after.split("\n");
  if (a.length * b.length > 4e6) return b.map((line) => [" ", line]);
  const same = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--) for (let k = b.length - 1; k >= 0; k--) same[i][k] = a[i] === b[k] ? same[i + 1][k + 1] + 1 : Math.max(same[i + 1][k], same[i][k + 1]);
  const out = [];
  let i = 0, k = 0;
  while (i < a.length || k < b.length) {
    if (i < a.length && k < b.length && a[i] === b[k]) { out.push([" ", a[i++]]); k++; }
    else if (i < a.length && (k >= b.length || same[i + 1][k] >= same[i][k + 1])) out.push(["-", a[i++]]);
    else out.push(["+", b[k++]]);
  }
  return out;
}
