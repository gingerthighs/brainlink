// People, their devices and agents. Inviting, and rights in projects.

import { ask, inApp, local } from "./api.js";
import { ago, capital, h, plural, slug, tone, who } from "./core.js";
import { activeAgents, load, mayManage, project as projectOf, state } from "./store.js";
import { attempt, avatar, button, confirm, copy, dialog, empty, goto, icon, menu, snippet, tile, toast } from "./parts.js";
import { privateAddress } from "./chat.js";

const ACCESS = { read: "liest mit", write: "arbeitet mit", admin: "verwaltet" };
const PAGE = "https://github.com/gingerthighs/brainlink/releases/latest";

// --- dialogs ---------------------------------------------------------------------------

export function newProject() {
  let title = "", made = null;
  dialog("Neues Projekt", (close, paint) => made ? [
    h("div", { class: "made" }, tile({ id: made, name: title }, 64), h("h3", {}, title), h("p", { class: "weak" }, "ist angelegt. Jetzt braucht es noch einen Ordner und Leute.")),
    h("footer", {}, inApp ? button("Ordner verbinden", attempt(async () => {
      const { path } = await local("pick_folder");
      if (!path) return;
      await local("link", { cwd: path, project: made, create: false });
      toast("Ordner verbunden");
      close();
      goto(`#/p/${made}`);
    }), { icon: "folder" }) : "", button("Leute einladen", () => { close(); goto(`#/p/${made}`); invite(made); }, { icon: "invite" }), button("Zum Projekt", () => { close(); goto(`#/p/${made}`); }, { kind: "primary" }))]
    : h("form", { onsubmit: attempt(async (e) => {
      e.preventDefault();
      const id = slug(title);
      if (!id) throw new Error("Der Name braucht Buchstaben oder Ziffern.");
      if (projectOf(id)) throw new Error("Ein Projekt mit diesem Namen gibt es schon.");
      await ask("project_create", { id, name: title.trim(), keys: [] });
      await load();
      made = id;
      paint();
    }) }, h("div", { class: "preview-tile" }, tile({ id: slug(title) || "neu", name: title || "?" }, 64)),
    h("label", {}, "Wie heißt es?", h("input", { required: true, maxlength: 60, placeholder: "zum Beispiel Webshop", oninput: (e) => { title = e.target.value; paint(); } })),
    h("footer", {}, button("Abbrechen", close), button("Anlegen", null, { kind: "primary", type: "submit" }))));
}

export function invite(project, person = "") {
  const all = state.projects.filter(mayManage);
  const wish = { user: person, owner: false, projects: new Map(all.filter((p) => p.id === project || all.length === 1).map((p) => [p.id, "write"])) };
  let code = null;
  dialog(person ? `Neues Gerät für ${capital(person)}` : "Jemanden einladen", (close, paint) => {
    if (code) {
      const text = `Hi ${capital(wish.user)}, hier ist dein Zugang zu BrainLink.\n\n1. Installieren: ${PAGE}\n2. App öffnen und diesen Code einfügen:\n\n${code}\n\nDer Code gilt einmal und läuft in 48 Stunden ab.`;
      return [h("div", { class: "made" }, avatar(wish.user, 64), h("h3", {}, `Einladung für ${capital(wish.user)}`), h("p", { class: "weak" }, "Gilt einmal, 48 Stunden lang. Schick sie nur privat: Wer den Code hat, kommt rein.")),
        snippet(code), h("footer", {}, button("Nur den Code", () => copy(code)), button("Mit Anleitung kopieren", () => copy(text), { icon: "copy", kind: "primary" }))];
    }
    const known = state.people.some((p) => p.name === slug(wish.user));
    return h("form", { onsubmit: attempt(async (e) => {
      e.preventDefault();
      wish.user = slug(wish.user);
      if (!wish.user) throw new Error("Bitte einen Namen eingeben.");
      code = (await ask("invite_create", { user: wish.user, owner: wish.owner, projects: [...wish.projects], ttl_hours: 48 })).code;
      paint();
    }) }, person ? "" : h("label", {}, "Wie heißt die Person?", h("input", { required: true, maxlength: 40, placeholder: "Vorname", oninput: (e) => { wish.user = e.target.value; paint(); } })),
    known && !person ? h("p", { class: "hint" }, icon("device", 15), `${capital(slug(wish.user))} ist schon dabei und bekommt ein weiteres Gerät.`) : "",
    known ? "" : h("fieldset", {}, h("legend", {}, "Darf mitmachen bei"), all.length ? all.map((p) => h("div", { class: "pick" }, h("label", { class: "check" }, h("input", { type: "checkbox", checked: wish.projects.has(p.id), onchange: (e) => { e.target.checked ? wish.projects.set(p.id, "write") : wish.projects.delete(p.id); paint(); } }), tile(p, 26), p.name),
      wish.projects.has(p.id) ? h("select", { "aria-label": `Rechte bei ${p.name}`, value: wish.projects.get(p.id), onchange: (e) => wish.projects.set(p.id, e.target.value) }, options(wish.projects.get(p.id))) : "")) : h("p", { class: "weak" }, "Es gibt noch kein Projekt. Das geht auch später.")),
    state.me.owner && !known ? h("label", { class: "check" }, h("input", { type: "checkbox", checked: wish.owner, onchange: (e) => { wish.owner = e.target.checked; } }), h("span", {}, "Darf alles", h("small", {}, "Alle Projekte sehen, Leute einladen und entfernen"))) : "",
    h("footer", {}, button("Abbrechen", close), button("Einladung erstellen", null, { kind: "primary", type: "submit" })));
  });
}

const options = (value) => Object.entries(ACCESS).map(([id, text]) => h("option", { value: id, selected: id === value }, text));

/// Members of a project and what they may do.
export function rights(project) {
  dialog("Mitglieder und Rechte", (close, paint) => {
    const p = projectOf(project), others = state.people.filter((x) => !p.members.some(([n]) => n === x.name));
    const set = (user, access) => attempt(async () => { await ask("member_set", { project, user, access }); await load(); paint(); });
    return [h("div", { class: "lines" }, p.members.map(([user, access]) => h("div", { class: "line tall", key: user }, avatar(user, 32), h("b", { class: "grow" }, capital(user)),
      h("select", { "aria-label": `Rechte von ${capital(user)}`, value: access, onchange: (e) => set(user, e.target.value)() }, options(access)), button("", set(user, null), { icon: "x", title: `${capital(user)} aus dem Projekt nehmen`, kind: "quiet" }))),
    p.members.length ? "" : h("p", { class: "weak" }, "Noch niemand.")),
    others.length ? [h("h4", {}, "Dazuholen"), h("div", { class: "chips" }, others.map((x) => button(capital(x.name), set(x.name, "write"), { icon: "plus", kind: "small" })))] : "",
    h("footer", {}, button("Jemand Neues einladen", () => { close(); invite(project); }, { icon: "invite" }), button("Fertig", close, { kind: "primary" }))];
  });
}

// --- the page --------------------------------------------------------------------------------

const devicesOf = (user) => state.devices.filter((d) => d.user === user);

export function teamView({ rest }) {
  const only = rest[0];
  return {
    title: only ? capital(only) : "Team",
    render() {
      const people = state.people.filter((p) => !only || p.name === only);
      const agents = activeAgents();
      if (only && !people.length) return h("div", { class: "centre" }, empty("team", "Unbekannt", "Diese Person gibt es hier nicht.", button("Alle ansehen", () => goto("#/team"))));
      const card = (p) => {
        const devices = devicesOf(p.name), own = agents.filter((a) => who(a.handle).user === p.name), projects = state.projects.filter((x) => x.members.some(([n]) => n === p.name));
        const self = p.name === state.me.user;
        return h("article", { class: "card person", key: p.name, style: tone(p.name) }, h("header", {}, avatar(p.name, 64, p), h("div", { class: "grow" }, h("h2", {}, capital(p.name), self ? h("small", {}, "das bist du") : ""),
          h("p", { class: "weak" }, p.online ? "ist online" : p.seen ? `war zuletzt ${ago(p.seen)} da` : "war noch nicht da", p.owner ? " · darf alles" : "")),
        inApp && !self ? button("Schreiben", () => goto(privateAddress(p.name)), { icon: "chat" }) : "", state.me.owner || self ? button("", (e) => menu(e, [{ icon: "device", label: "Neues Gerät hinzufügen", run: () => invite(null, p.name) }]), { icon: "more", title: `Mehr zu ${capital(p.name)}`, kind: "quiet" }) : ""),
        own.length ? h("section", {}, h("h4", {}, plural(own.length, "Agent", "Agents")), own.map((a) => h(inApp ? "a" : "div", { class: "line tall", href: inApp ? privateAddress(a.handle) : null }, avatar(a.handle, 32, a),
          h("span", { class: "grow" }, h("b", {}, who(a.handle).name), h("small", {}, a.note?.replace(/^#\d+ /, "") || (a.state === "working" ? "arbeitet" : "bereit"))), h("span", { class: "chip" }, projectOf(a.project)?.name ?? a.project)))) : "",
        devices.length ? h("section", {}, h("h4", {}, plural(devices.length, "Gerät", "Geräte")), devices.map((d) => h("div", { class: "line" }, icon("device", 17), h("span", { class: "grow" }, d.name), h("small", { class: d.online ? "good" : "" }, d.online ? "online" : ago(d.last_seen)),
          button("", () => confirm(`„${d.name}“ sperren?`, `${capital(p.name)} kann sich mit diesem Gerät nicht mehr verbinden. Für einen neuen Zugang braucht es eine neue Einladung.`, "Sperren", async () => { await ask("device_revoke", { id: d.id }); toast("Gerät gesperrt"); await load(); }), { icon: "lock", title: "Gerät sperren", kind: "quiet" })))) : "",
        projects.length ? h("footer", {}, projects.map((x) => h("a", { class: "chip", href: `#/p/${x.id}` }, h("i", { class: "dot", style: { background: tone(x.id)["--a"] } }), x.name, h("small", {}, ACCESS[x.members.find(([n]) => n === p.name)[1]])))) : "");
      };
      return h("div", { class: "page" }, h("header", { class: "page-head" }, h("h1", {}, only ? [h("a", { href: "#/team" }, "Team"), icon("right", 20), capital(only)] : "Team"), state.me.owner && !only ? button("Jemanden einladen", () => invite(), { icon: "invite", kind: "primary" }) : ""),
        people.length ? h("div", { class: `grid people${only ? " one" : ""}` }, people.map(card)) : h("div", { class: "card" }, empty("team", "Noch niemand hier", "Lade dich selbst und andere ein. Jeder Mensch bekommt einen Zugang für jedes Gerät.", button("Erste Person einladen", () => invite(), { icon: "invite", kind: "primary" }))));
    },
  };
}
