// People, their devices and agents. Inviting, and rights in projects.

import { ask, inApp, local } from "./api.js";
import { ago, capital, h, mood, plural, slug, tone, who } from "./core.js";
import { activeAgents, load, mayManage, project as projectOf, state } from "./store.js";
import { attempt, avatar, button, confirm, copy, dialog, empty, goto, icon, menu, snippet, tile, toast } from "./parts.js";
import { privateAddress } from "./chat.js";

const ACCESS = { read: "can read", write: "can write", admin: "manages" };
const PAGE = "https://github.com/gingerthighs/brainlink/releases/latest";

// --- dialogs ---------------------------------------------------------------------------

export function newProject() {
  let title = "", made = null;
  dialog("New project", (close, paint) => made ? [
    h("div", { class: "made" }, tile({ id: made, name: title }, 64), h("h3", {}, title), h("p", { class: "weak" }, "is ready. Now it needs a folder and people.")),
    h("footer", {}, inApp ? button("Connect a folder", attempt(async () => {
      const { path } = await local("pick_folder");
      if (!path) return;
      await local("link", { cwd: path, project: made, create: false });
      toast("Folder connected");
      await load();
      close();
      goto(`#/p/${made}`);
    }), { icon: "folder" }) : "", button("Invite people", () => { close(); goto(`#/p/${made}`); invite(made); }, { icon: "invite" }), button("Go to the project", () => { close(); goto(`#/p/${made}`); }, { kind: "primary" }))]
    : h("form", { onsubmit: attempt(async (e) => {
      e.preventDefault();
      const id = slug(title);
      if (!id) throw new Error("The name needs letters or digits.");
      if (projectOf(id)) throw new Error("There already is a project with this name.");
      await ask("project_create", { id, name: title.trim(), keys: [] });
      await load();
      made = id;
      paint();
    }) }, h("div", { class: "preview-tile" }, tile({ id: slug(title) || "new", name: title || "?" }, 64)),
    h("label", {}, "What is it called?", h("input", { required: true, maxlength: 60, placeholder: "for example Webshop", oninput: (e) => { title = e.target.value; paint(); } })),
    h("footer", {}, button("Cancel", close), button("Create", null, { kind: "primary", type: "submit" }))));
}

export function invite(project, person = "") {
  const all = state.projects.filter(mayManage);
  const wish = { user: person, owner: false, projects: new Map(all.filter((p) => p.id === project || all.length === 1).map((p) => [p.id, "write"])) };
  let code = null;
  dialog(person ? `New device for ${capital(person)}` : "Invite someone", (close, paint) => {
    if (code) {
      const text = `Hi ${capital(wish.user)}, here is your access to BrainLink.\n\n1. Install it: ${PAGE}\n2. Open the app and paste this code:\n\n${code}\n\nThe code works once and expires in 48 hours.`;
      return [h("div", { class: "made" }, avatar(wish.user, 64), h("h3", {}, `Invitation for ${capital(wish.user)}`), h("p", { class: "weak" }, "Works once, for 48 hours. Send it in private: whoever has the code gets in.")),
        snippet(code), h("footer", {}, button("Only the code", () => copy(code)), button("Copy with instructions", () => copy(text), { icon: "copy", kind: "primary" }))];
    }
    const known = state.people.some((p) => p.name === slug(wish.user));
    return h("form", { onsubmit: attempt(async (e) => {
      e.preventDefault();
      wish.user = slug(wish.user);
      if (!wish.user) throw new Error("Please enter a name.");
      code = (await ask("invite_create", { user: wish.user, owner: wish.owner, projects: [...wish.projects], ttl_hours: 48 })).code;
      paint();
    }) }, person ? "" : h("label", {}, "What is their name?", h("input", { required: true, maxlength: 40, placeholder: "First name", oninput: (e) => { wish.user = e.target.value; paint(); } })),
    known && !person ? h("p", { class: "hint" }, icon("device", 15), `${capital(slug(wish.user))} is already here and gets one more device.`) : "",
    known ? "" : h("fieldset", {}, h("legend", {}, "May take part in"), all.length ? all.map((p) => h("div", { class: "pick" }, h("label", { class: "check" }, h("input", { type: "checkbox", checked: wish.projects.has(p.id), onchange: (e) => { e.target.checked ? wish.projects.set(p.id, "write") : wish.projects.delete(p.id); paint(); } }), tile(p, 26), p.name),
      wish.projects.has(p.id) ? h("select", { "aria-label": `Rights in ${p.name}`, value: wish.projects.get(p.id), onchange: (e) => wish.projects.set(p.id, e.target.value) }, options(wish.projects.get(p.id))) : "")) : h("p", { class: "weak" }, "There is no project yet. You can do this later.")),
    state.me.owner && !known ? h("label", { class: "check" }, h("input", { type: "checkbox", checked: wish.owner, onchange: (e) => { wish.owner = e.target.checked; } }), h("span", {}, "May do everything", h("small", {}, "See all projects, invite and remove people"))) : "",
    h("footer", {}, button("Cancel", close), button("Create the invitation", null, { kind: "primary", type: "submit" })));
  });
}

const options = (value) => Object.entries(ACCESS).map(([id, text]) => h("option", { value: id, selected: id === value }, text));

/// Members of a project and what they may do.
export function rights(project) {
  dialog("Members and rights", (close, paint) => {
    const p = projectOf(project), others = state.people.filter((x) => !p.members.some(([n]) => n === x.name));
    const set = (user, access) => attempt(async () => { await ask("member_set", { project, user, access }); await load(); paint(); });
    return [h("div", { class: "lines" }, p.members.map(([user, access]) => h("div", { class: "line tall", key: user }, avatar(user, 32), h("b", { class: "grow" }, capital(user)),
      h("select", { "aria-label": `Rights of ${capital(user)}`, value: access, onchange: (e) => set(user, e.target.value)() }, options(access)), button("", set(user, null), { icon: "x", title: `Remove ${capital(user)} from the project`, kind: "quiet" }))),
    p.members.length ? "" : h("p", { class: "weak" }, "Nobody yet.")),
    others.length ? [h("h4", {}, "Add"), h("div", { class: "chips" }, others.map((x) => button(capital(x.name), set(x.name, "write"), { icon: "plus", kind: "small" })))] : "",
    h("footer", {}, button("Invite someone new", () => { close(); invite(project); }, { icon: "invite" }), button("Done", close, { kind: "primary" }))];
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
      if (only && !people.length) return h("div", { class: "centre" }, empty("team", "Unknown", "There is nobody here with this name.", button("See everyone", () => goto("#/team"))));
      const card = (p) => {
        const devices = devicesOf(p.name), own = agents.filter((a) => who(a.handle).user === p.name), projects = state.projects.filter((x) => x.members.some(([n]) => n === p.name));
        const self = p.name === state.me.user;
        return h("article", { class: "card person", key: p.name, style: tone(p.name) }, h("header", {}, avatar(p.name, 64, p), h("div", { class: "grow" }, h("h2", {}, capital(p.name), self ? h("small", {}, "that is you") : ""),
          h("p", { class: "weak" }, p.online ? "is online" : p.seen ? `last seen ${ago(p.seen)}` : "was never here yet", p.owner ? " · may do everything" : "")),
        inApp && !self ? button("Write", () => goto(privateAddress(p.name)), { icon: "chat" }) : "", state.me.owner || self ? button("", (e) => menu(e, [{ icon: "device", label: "Add a new device", run: () => invite(null, p.name) }]), { icon: "more", title: `More about ${capital(p.name)}`, kind: "quiet" }) : ""),
        own.length ? h("section", {}, h("h4", {}, plural(own.length, "agent", "agents")), own.map((a) => h(inApp ? "a" : "div", { class: "line tall", href: inApp ? privateAddress(a.handle) : null }, avatar(a.handle, 32, a),
          h("span", { class: "grow" }, h("b", {}, who(a.handle).name), h("small", {}, a.note?.replace(/^#\d+ /, "") || mood(a)[0])), h("span", { class: "chip" }, projectOf(a.project)?.name ?? a.project)))) : "",
        devices.length ? h("section", {}, h("h4", {}, plural(devices.length, "device", "devices")), devices.map((d) => h("div", { class: "line" }, icon("device", 17), h("span", { class: "grow" }, d.name), h("small", { class: d.online ? "good" : "" }, d.online ? "online" : ago(d.last_seen)),
          button("", () => confirm(`Lock out “${d.name}”?`, `${capital(p.name)} can no longer connect with this device. Getting back in takes a new invitation.`, "Lock out", async () => { await ask("device_revoke", { id: d.id }); toast("Device locked out"); await load(); }), { icon: "lock", title: "Lock out device", kind: "quiet" })))) : "",
        projects.length ? h("footer", {}, projects.map((x) => h("a", { class: "chip", href: `#/p/${x.id}` }, h("i", { class: "dot", style: { background: tone(x.id)["--a"] } }), x.name, h("small", {}, ACCESS[x.members.find(([n]) => n === p.name)[1]])))) : "");
      };
      return h("div", { class: "page" }, h("header", { class: "page-head" }, h("h1", {}, only ? [h("a", { href: "#/team" }, "Team"), icon("right", 20), capital(only)] : "Team"), state.me.owner && !only ? button("Invite someone", () => invite(), { icon: "invite", kind: "primary" }) : ""),
        people.length ? h("div", { class: `grid people${only ? " one" : ""}` }, people.map(card)) : h("div", { class: "card" }, empty("team", "Nobody here yet", "Invite yourself and others. Everyone gets their own access for each device.", button("Invite the first person", () => invite(), { icon: "invite", kind: "primary" }))));
    },
  };
}
