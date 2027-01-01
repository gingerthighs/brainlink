// The whole page. Everything from the server is inserted as text, never as
// HTML, because notes and messages are written by other people and agents.

const $ = (selector) => document.querySelector(selector);

function h(tag, props = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(props)) {
    if (name.startsWith("on")) element.addEventListener(name.slice(2), value);
    else if (name in element && name !== "list") element[name] = value;
    else element.setAttribute(name, value);
  }
  element.append(...children.flat().filter((c) => c != null && c !== false));
  return element;
}

// --- server ------------------------------------------------------------------

let token = localStorage.getItem("brainlink-token");

async function ask(op, fields = {}) {
  const res = await fetch("/api", {
    method: "POST",
    headers: { "Content-Type": "application/json", ...(token && { Authorization: `Bearer ${token}` }) },
    body: JSON.stringify({ op, ...fields }),
  }).catch(() => { throw new Error("Der Server ist nicht erreichbar."); });
  const data = await res.json();
  if (res.status === 401 && op !== "login") {
    signOut();
    throw new Error("Bitte neu anmelden.");
  }
  if (!res.ok) throw new Error(data.message);
  return data;
}

function signOut() {
  token = null;
  localStorage.removeItem("brainlink-token");
  $("#shell").hidden = true;
  $("#login").hidden = false;
  $("#password").focus();
}

let toastTimer;
function toast(text, bad = false) {
  const box = $("#toast");
  box.textContent = text;
  box.className = bad ? "bad" : "";
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { box.textContent = ""; }, bad ? 8000 : 4000);
}

/// Wraps an action of the user: errors become a message, then the view reloads.
const action = (run) => async (event) => {
  event?.preventDefault();
  try {
    await run(event);
    await refresh(true);
  } catch (e) {
    toast(e.message, true);
  }
};

// --- small parts ---------------------------------------------------------------

const number = new Intl.NumberFormat("de");
const colors = ["#7ea6ff", "#54d6b2", "#f2a06e", "#cd94ff", "#f0cd69", "#ff8aaa"];

function person(name) {
  let hash = 7;
  for (const c of name.split("/")[0]) hash = (hash * 31 + c.codePointAt(0)) >>> 0;
  const element = h("span", { className: "who" }, name);
  element.style.color = colors[hash % colors.length];
  return element;
}

function when(ms) {
  const date = new Date(ms), minutes = (Date.now() - ms) / 60000;
  if (minutes < 1) return "gerade eben";
  if (minutes < 60) return `vor ${Math.floor(minutes)} min`;
  const today = date.toDateString() === new Date().toDateString();
  return date.toLocaleString("de", today ? { timeStyle: "short" } : { dateStyle: "short", timeStyle: "short" });
}

const size = (bytes) => bytes < 1e6 ? `${Math.ceil(bytes / 1e3)} KB` : `${(bytes / 1e6).toFixed(1).replace(".", ",")} MB`;
const dot = (on) => h("span", { className: on ? "dot on" : "dot", title: on ? "online" : "offline" });
const empty = (text) => h("div", { className: "empty" }, text);
const slug = (text) => text.trim().toLowerCase().replace(/ä/g, "ae").replace(/ö/g, "oe").replace(/ü/g, "ue").replace(/ß/g, "ss").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");

function copyable(text) {
  return h("div", {},
    h("code", { className: "code" }, text),
    h("button", {
      onclick: async (event) => {
        // The clipboard API only exists with HTTPS or on localhost.
        if (navigator.clipboard) {
          await navigator.clipboard.writeText(text);
          return toast("Kopiert.");
        }
        getSelection().selectAllChildren(event.target.previousSibling);
        toast("Markiert. Kopieren mit Strg+C.");
      },
    }, "Kopieren"));
}

/// The button asks again before it does something that cannot be undone.
function danger(label, question, run) {
  const button = h("button", { className: "danger tiny" }, label);
  let sure = false;
  button.addEventListener("click", (event) => {
    if (sure) return action(run)(event);
    sure = true;
    button.textContent = question;
    setTimeout(() => { sure = false; button.textContent = label; }, 5000);
  });
  return button;
}

/// A small, safe part of Markdown.
function markdown(text) {
  const out = h("div", { className: "text" });
  const inline = (line) => line.split(/(`[^`]+`|\*\*[^*]+\*\*)/).map((part) =>
    part.startsWith("`") && part.length > 2 ? h("code", {}, part.slice(1, -1))
      : part.startsWith("**") && part.length > 4 ? h("strong", {}, part.slice(2, -2)) : part);
  let code = null, list = null, paragraph = null;
  for (const line of text.split("\n")) {
    if (line.trimStart().startsWith("```")) {
      if (code) code = null;
      else out.append(h("pre", {}, code = h("code")));
      list = paragraph = null;
      continue;
    }
    if (code) {
      code.append(line + "\n");
      continue;
    }
    const heading = line.match(/^(#{1,6})\s+(.*)/), item = line.match(/^\s*(?:[-*+]|\d+\.)\s+(.*)/);
    if (heading) {
      out.append(h(`h${Math.min(heading[1].length, 3)}`, {}, inline(heading[2])));
      list = paragraph = null;
    } else if (item) {
      if (!list) out.append(list = h("ul"));
      list.append(h("li", {}, inline(item[1])));
      paragraph = null;
    } else if (!line.trim()) {
      list = paragraph = null;
    } else {
      if (paragraph) paragraph.append(h("br"));
      else out.append(paragraph = h("p"));
      paragraph.append(...inline(line));
      list = null;
    }
  }
  return out;
}

// --- updates ---------------------------------------------------------------------

const newer = (a, b) => {
  const parts = (v) => v.replace(/^v/, "").split(".").map(Number);
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < 3; i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) > (y[i] || 0);
  return false;
};

/// Asked by the browser, at most once per hour, so the server needs no access to GitHub.
async function latestRelease(repo) {
  const known = JSON.parse(sessionStorage.getItem("release") || "null");
  if (known && Date.now() - known.at < 3600e3) return known;
  const res = await fetch(`https://api.github.com/repos/${repo}/releases/latest`);
  if (!res.ok) throw new Error("GitHub antwortet nicht.");
  const release = await res.json();
  const found = { at: Date.now(), version: release.tag_name, url: release.html_url };
  sessionStorage.setItem("release", JSON.stringify(found));
  return found;
}

async function versionCard(box, overview, force) {
  if (force) sessionStorage.removeItem("release");
  const check = h("button", { className: "tiny", onclick: () => versionCard(box, overview, true) }, "Nach Updates suchen");
  let text = "Ob es ein Update gibt, ließ sich nicht prüfen.", more = [];
  try {
    const release = await latestRelease(overview.repo);
    text = "Aktuell.";
    if (newer(release.version, overview.version)) {
      box.classList.add("update");
      text = `Version ${release.version.replace(/^v/, "")} ist da.`;
      more = [
        h("p", {}, "Im Ordner mit der ", h("code", {}, "docker-compose.yml"), " ausführen, oder in Arcane, Portainer und Co. auf „Aktualisieren“ klicken:"),
        copyable("docker compose pull && docker compose up -d"),
        h("p", { className: "small" }, h("a", { href: release.url, target: "_blank", rel: "noreferrer" }, "Was ist neu?")),
      ];
    }
  } catch { /* offline, or nothing released yet */ }
  box.replaceChildren(h("div", { className: "row" }, h("span", { className: "grow" }, h("strong", {}, `Version ${overview.version}`), " · ", text),
    h("span", { className: "weak small" }, `Datenbank ${size(overview.bytes)}`), check), ...more);
}

// --- views -------------------------------------------------------------------------
// A view builds its fixed parts once and returns a function that loads the rest.

function head(title, ...more) {
  return h("div", { className: "head" }, h("h1", {}, title), h("span", { className: "grow" }), ...more);
}

function overviewView(main) {
  const tiles = h("div", { className: "tiles" }), agents = h("div", { className: "card" }), version = h("div", { className: "card" });
  main.append(head("Übersicht"), tiles, agents, version);
  let checked = false;
  return async () => {
    const [o, { devices }, { agents: all }, { projects }] = await Promise.all([
      ask("overview"), ask("device_list"), ask("agent_list", { project: null }), ask("project_list")]);
    const active = all.filter((a) => a.state !== "gone");
    const tile = (value, label) => h("div", { className: "tile" }, h("b", {}, value), h("span", { className: "weak" }, label));
    tiles.replaceChildren(
      tile(`${devices.filter((d) => d.online).length} / ${devices.length}`, "Geräte online"),
      tile(number.format(active.length), "Agents aktiv"), tile(number.format(projects.length), "Projekte"),
      tile(number.format(o.notes), "Notizen"), tile(number.format(o.messages), "Nachrichten"),
      tile(number.format(o.tasks), "offene Aufgaben"));
    agents.replaceChildren(h("h2", {}, "Gerade aktiv"), ...active.map((a) => h("div", { className: "row" },
      dot(a.state === "working"), person(a.handle), h("span", { className: "grow" }, a.note || (a.state === "working" ? "arbeitet" : "bereit")),
      h("a", { href: `#/p/${a.project}/notizen` }, a.project), h("span", { className: "weak small" }, [a.device, a.git?.branch].filter(Boolean).join(" · ")))),
    active.length ? "" : h("p", { className: "weak" }, "Im Moment arbeitet niemand."));
    if (!checked) {
      checked = true;
      versionCard(version, o);
    }
  };
}

function projectsView(main) {
  const cards = h("div", { className: "cards" }), name = h("input", { type: "text", placeholder: "Name des neuen Projekts", ariaLabel: "Name des neuen Projekts", required: true });
  main.append(head("Projekte"), cards, h("form", {
    className: "card line",
    onsubmit: action(async () => {
      const id = slug(name.value);
      if (!id) throw new Error("Der Name braucht Buchstaben oder Ziffern.");
      await ask("project_create", { id, name: name.value.trim(), keys: [] });
      name.value = "";
      toast(`Projekt „${id}“ ist angelegt.`);
    }),
  }, name, h("button", { className: "primary" }, "Anlegen")),
  h("p", { className: "weak small" }, "Einen Ordner verbindest du auf dem PC: im Projektordner ", h("code", {}, "brainlink link NAME"), " ausführen."));
  return async () => {
    const { projects } = await ask("project_list");
    cards.replaceChildren(...projects.map((p) => h("a", { className: "card", href: `#/p/${p.id}/notizen` },
      h("h3", {}, p.name || p.id), h("p", { className: "weak small" }, p.members.map((m) => m[0]).join(", ") || "noch niemand"),
      ...p.keys.filter((k) => k.startsWith("remote:")).slice(0, 2).map((k) => h("div", { className: "weak small" }, k.slice(7))))));
    if (!projects.length) cards.replaceChildren(empty("Noch kein Projekt."));
  };
}

function inviteForm(projects, users) {
  const name = h("input", { type: "text", placeholder: "Name der Person", ariaLabel: "Name der Person", required: true });
  const project = h("select", { ariaLabel: "Projekt" }), owner = h("input", { type: "checkbox", id: "owner" }), result = h("div");
  const fill = (list) => {
    const before = project.value;
    project.replaceChildren(h("option", { value: "" }, "ohne Projekt"), ...list.map((p) => h("option", { value: p.id }, p.id)));
    project.value = list.some((p) => p.id === before) ? before : list.length === 1 ? list[0].id : "";
  };
  const form = h("form", {
    className: "line",
    onsubmit: action(async () => {
      const user = slug(name.value);
      if (!user) throw new Error("Der Name braucht Buchstaben oder Ziffern.");
      const { code } = await ask("invite_create", { user, owner: owner.checked, projects: project.value ? [[project.value, "write"]] : [], ttl_hours: 48 });
      result.replaceChildren(h("p", {}, "Für ", person(user), "Gilt einmal, 48 Stunden lang. Nur privat verschicken."), copyable(code));
      name.value = "";
    }),
  }, name, project, h("label", { htmlFor: "owner" }, owner, " darf alles"), h("button", { className: "primary" }, "Einladen"));
  return { fill, element: h("div", { className: "card" }, h("h2", {}, "Einladen"), form, h("p", { className: "weak small" }, "Ein Name, den es schon gibt, bekommt ein weiteres Gerät."), result) };
}

function peopleView(main) {
  const list = h("div"), invite = inviteForm();
  main.append(head("Personen"), list, invite.element);
  return async () => {
    const [{ users }, { devices }, { projects }] = await Promise.all([ask("overview"), ask("device_list"), ask("project_list")]);
    invite.fill(projects);
    list.replaceChildren(...users.map((u) => h("div", { className: "card" },
      h("div", { className: "head" }, h("h3", {}, person(u.name)), u.owner && h("span", { className: "tag" }, "darf alles"),
        h("span", { className: "weak small" }, projects.filter((p) => p.members.some((m) => m[0] === u.name)).map((p) => p.id).join(", "))),
      ...devices.filter((d) => d.user === u.name).map((d) => h("div", { className: "row" }, dot(d.online), h("span", { className: "grow" }, d.name),
        h("span", { className: "weak small" }, d.online ? "online" : `zuletzt ${when(d.last_seen)}`),
        danger("Sperren", "Wirklich sperren?", () => ask("device_revoke", { id: d.id }).then(() => toast(`„${d.name}“ ist gesperrt.`))))),
      devices.some((d) => d.user === u.name) ? "" : h("p", { className: "weak small" }, "Kein Gerät verbunden."))));
    if (!users.length) list.replaceChildren(empty("Noch niemand da. Lade dich unten selbst ein, mit „darf alles“."));
  };
}

const tabs = { notizen: notesTab, chat: chatTab, aufgaben: tasksTab, mitglieder: membersTab };

function projectView(main, id, tab = "notizen", ...rest) {
  const build = tabs[tab] ?? notesTab, body = h("div");
  main.append(head(id, h("a", { href: "#/projekte" }, "Alle Projekte")),
    h("div", { className: "tabs" }, Object.keys(tabs).map((t) => h("a", { href: `#/p/${id}/${t}`, className: t === tab ? "here" : "" }, t[0].toUpperCase() + t.slice(1)))), body);
  return build(body, id, rest.join("/"));
}

function notesTab(body, project, open) {
  const search = h("input", { type: "search", placeholder: "Suchen, auch nach Bedeutung", ariaLabel: "Notizen durchsuchen" });
  const list = h("div", { className: "list" }), text = h("article");
  body.append(h("div", { className: "notes" }, h("div", {}, search, list), text));
  const link = (path, label, extra) => h("a", { href: `#/p/${project}/notizen/${path.split("/").map(encodeURIComponent).join("/")}`, className: path === open ? "here" : "" }, label, extra);
  let shown, timer;
  const load = async () => {
    const query = search.value.trim();
    if (query.length > 1) {
      const { hits } = await ask("search", { project, query, limit: 20 });
      if (query !== search.value.trim()) return;
      const weak = hits.length && hits[0].score < 0.25;
      list.replaceChildren(weak ? h("div", { className: "folder" }, "Nichts passt genau. Ähnlich:") : "", ...hits.map((x) => link(x.path, x.path, h("div", { className: "weak small" }, x.heading))));
      if (!hits.length) list.replaceChildren(empty("Nichts gefunden."));
    } else {
      const notes = (await ask("note_list", { project })).notes.filter((n) => !n.deleted);
      const split = (p) => [p.slice(0, p.lastIndexOf("/") + 1), p.slice(p.lastIndexOf("/") + 1).replace(/\.md$/, "")];
      notes.sort((a, b) => split(a.path)[0].localeCompare(split(b.path)[0]) || a.path.localeCompare(b.path));
      let folder = "";
      list.replaceChildren(...notes.flatMap((n) => {
        const [dir, name] = split(n.path), title = dir !== folder && h("div", { className: "folder" }, dir.slice(0, -1));
        folder = dir;
        return [title, link(n.path, name)].filter(Boolean);
      }));
      if (!notes.length) list.replaceChildren(empty("Noch keine Notizen."));
    }
    if (!open) return text.replaceChildren(empty("Links eine Notiz auswählen."));
    const note = await ask("note_get", { project, path: open, rev: null }).catch(() => null);
    if (!note) return text.replaceChildren(empty("Diese Notiz gibt es nicht."));
    if (note.rev === shown) return;
    shown = note.rev;
    text.replaceChildren(h("p", { className: "weak small" }, `${note.path} · `, person(note.by), `${when(note.updated)}`), note.deleted ? empty("Diese Notiz wurde gelöscht.") : markdown(note.content));
  };
  search.addEventListener("input", () => {
    clearTimeout(timer);
    timer = setTimeout(() => load().catch((e) => toast(e.message, true)), 200);
  });
  return load;
}

function chatTab(body, project, topic) {
  const list = h("div", { className: "card" }), conv = `#${project}${topic ? `/${topic}` : ""}`;
  body.append(h("p", { className: "weak small" }, "Gruppen-Chat zum Mitlesen. Schreiben geht in der App. Private Chats zeigt diese Seite nicht."), list);
  return async () => {
    const { messages } = await ask("msg_history", { conv, before: null, limit: 200 });
    list.replaceChildren(...messages.map((m) => h("div", { className: "message" }, person(m.from),
      h("span", { className: "weak small" }, [when(m.at), m.git?.branch].filter(Boolean).join(" · ")), h("div", { className: "body" }, m.body))));
    if (!messages.length) list.replaceChildren(empty("Noch keine Nachrichten."));
  };
}

function tasksTab(body, project) {
  const board = h("div", { className: "board" });
  body.append(board);
  return async () => {
    const { tasks } = await ask("task_list", { project, include_done: true });
    board.replaceChildren(...Object.entries({ open: "Offen", doing: "In Arbeit", blocked: "Blockiert", done: "Erledigt" }).map(([state, title]) => {
      const some = tasks.filter((t) => t.state === state);
      return h("section", {}, h("h2", {}, `${title} `, h("span", { className: "weak" }, some.length)),
        some.map((t) => h("div", { className: "card" }, h("strong", {}, `#${t.id} ${t.title}`), t.body && h("p", { className: "small" }, t.body),
          h("div", { className: "small" }, t.assignee ? person(t.assignee) : h("span", { className: "weak" }, "niemand "), h("span", { className: "weak" }, when(t.updated))))));
    }));
  };
}

function membersTab(body, project) {
  const list = h("div", { className: "card" });
  const user = h("select", { ariaLabel: "Person" }), names = { read: "lesen", write: "schreiben", admin: "verwalten" };
  const access = (value) => h("select", { ariaLabel: "Recht" }, Object.entries(names).map(([v, text]) => h("option", { value: v, selected: v === value }, text)));
  const right = access("write");
  body.append(list, h("form", { className: "card line", onsubmit: action(() => ask("member_set", { project, user: user.value, access: right.value })) },
    "Person hinzufügen", user, right, h("button", {}, "Hinzufügen")),
  h("div", { className: "card" }, h("h2", {}, "Projekt löschen"),
    h("p", { className: "weak" }, "Löscht Notizen, Chat und Aufgaben auf dem Server, für alle. Auf den PCs bleibt eine Kopie der Notizen in BrainLink/.removed."),
    danger("Projekt löschen", `„${project}“ endgültig löschen?`, async () => {
      await ask("project_delete", { project });
      toast(`Projekt „${project}“ ist gelöscht.`);
      location.hash = "#/projekte";
    })));
  return async () => {
    const [{ projects }, { users }] = await Promise.all([ask("project_list"), ask("overview")]);
    const members = projects.find((p) => p.id === project)?.members ?? [];
    list.replaceChildren(h("h2", {}, "Mitglieder"), ...members.map(([name, level]) => {
      const select = access(level);
      select.addEventListener("change", action(() => ask("member_set", { project, user: name, access: select.value })));
      return h("div", { className: "row" }, h("span", { className: "grow" }, person(name)), select,
        danger("Entfernen", "Wirklich entfernen?", () => ask("member_set", { project, user: name, access: null })));
    }), members.length ? "" : h("p", { className: "weak" }, "Noch niemand. Wer alles darf, sieht das Projekt trotzdem."));
    const rest = users.filter((u) => !members.some((m) => m[0] === u.name)), before = user.value;
    user.replaceChildren(...rest.map((u) => h("option", { value: u.name }, u.name)));
    if (rest.some((u) => u.name === before)) user.value = before;
    user.form.hidden = !rest.length;
  };
}

// --- start ---------------------------------------------------------------------------

let load = null;

async function refresh(now = false) {
  // Do not replace anything under the fingers of the user.
  const busy = document.activeElement?.closest("main select, main .danger");
  if (!load || (!now && (document.hidden || busy))) return;
  const current = load;
  try {
    await current();
  } catch (e) {
    if (current === load) toast(e.message, true);
  }
}

function show() {
  $("#login").hidden = true;
  $("#shell").hidden = false;
  const [view = "", ...rest] = location.hash.replace(/^#\/?/, "").split("/").map(decodeURIComponent);
  for (const a of document.querySelectorAll("nav a[data-view]")) {
    const here = a.dataset.view === (view === "p" ? "projekte" : view);
    a.classList.toggle("here", here);
    here ? a.setAttribute("aria-current", "page") : a.removeAttribute("aria-current");
  }
  const main = $("main");
  main.replaceChildren();
  const build = { projekte: projectsView, personen: peopleView, p: projectView }[view] ?? overviewView;
  load = build(main, ...rest);
  refresh(true);
}

$("#login form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const error = $("#login .error");
  error.textContent = "";
  try {
    token = (await ask("login", { password: $("#password").value })).token;
    localStorage.setItem("brainlink-token", token);
    $("#password").value = "";
    show();
  } catch (e) {
    error.textContent = { "wrong password": "Das Passwort stimmt nicht.", "too many attempts, please wait a minute": "Zu viele Versuche. Bitte eine Minute warten." }[e.message] ?? e.message;
  }
});
$("#logout").addEventListener("click", signOut);
addEventListener("hashchange", () => token && show());
document.addEventListener("visibilitychange", () => refresh());
setInterval(refresh, 5000);
token ? show() : signOut();
