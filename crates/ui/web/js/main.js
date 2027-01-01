// The frame around everything: navigation, addresses, and when to paint.

import { hasToken, inApp } from "./api.js";
import { capital, h, render, tone, who } from "./core.js";
import { activeAgents, blocked, changed, connect, isOnline, load, mayManage, project as projectOf, state, undecided, unread, unreadPrivate, watch } from "./store.js";
import { avatar, button, dialogs, goto, icon, stack, tile } from "./parts.js";
import { applyTheme, checkUpdate, settingsView } from "./settings.js";
import { enterView } from "./enter.js";
import { frameTitle, startFrame } from "./frame.js";
import { homeView } from "./home.js";
import { projectMenu, projectView } from "./project.js";
import { chatView } from "./chat.js";
import { notesView } from "./notes.js";
import { mapView } from "./map.js";
import { tasksView } from "./tasks.js";
import { proposalsView } from "./proposals.js";
import { invite, newProject, teamView } from "./people.js";
import { openPalette } from "./palette.js";

const app = document.getElementById("app");
const PAGES = { "": homeView, map: mapView, team: teamView, messages: chatView, settings: settingsView };
const TABS = { "": ["Overview", projectView], chat: ["Chat", chatView], notes: ["Notes", notesView], map: ["Map", mapView], tasks: ["Tasks", tasksView], proposals: ["Proposals", proposalsView] };

// --- addresses ---------------------------------------------------------------------

const decode = (text) => { try { return decodeURIComponent(text); } catch { return text; } };
let view = null, place = null, drawer = false;

function read() {
  const parts = location.hash.replace(/^#\/?/, "").split("/").filter(Boolean).map(decode);
  if (parts[0] === "p" && parts[1]) return { project: parts[1], page: TABS[parts[2] ?? ""] ? parts[2] ?? "" : "", rest: parts.slice(3) };
  return { project: null, page: PAGES[parts[0] ?? ""] ? parts[0] ?? "" : "", rest: parts.slice(1) };
}

function go() {
  const next = read();
  drawer = false;
  if (view && place && place.project === next.project && place.page === next.page && view.move) {
    if (!view.move(next)) return history.replaceState(null, "", place.hash);
  } else {
    view?.leave?.();
    view = (next.project ? TABS[next.page][1] : PAGES[next.page])(next);
    view.key = `${next.project ?? ""}|${next.page}|${view.move ? "" : next.rest.join("/")}`;
    view.paints?.(paint);
  }
  place = { ...next, hash: location.hash || "#/" };
  paint();
}

// --- painting ------------------------------------------------------------------------

let waiting = false, tab;
function paint() {
  waiting = false;
  if (state.phase !== "ready") {
    frameTitle("BrainLink");
    return render(app, enterView());
  }
  if (!view) return go();
  const badge = unreadPrivate() + blocked().length + undecided().length;
  document.title = `${badge ? `(${badge}) ` : ""}${view.title} · BrainLink`;
  frameTitle(document.title);
  render(app, h("div", { class: `shell${drawer ? " drawer" : ""}`, key: "shell" }, sidebar(), h("div", { class: "scrim", onclick: () => { drawer = false; paint(); } }),
    h("div", { class: "stage-area" }, topbar(), banner(), h("main", { key: view.key, class: view.full ? "full" : "", tabindex: -1 }, view.render()))));
  // On a narrow screen the tabs scroll. Counters make them wider later on.
  const tabs = document.querySelector(".tabs"), now = tabs && `${place.page} ${tabs.scrollWidth}`;
  if (now !== tab) tabs?.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  tab = now;
}
function soon() {
  if (waiting) return;
  waiting = true;
  // Without a visible page there are no animation frames.
  const run = () => { paint(); dialogs.forEach((again) => again()); };
  document.hidden ? setTimeout(run, 30) : requestAnimationFrame(run);
}

// --- sidebar -----------------------------------------------------------------------------

const here = (address) => (address === "#/" ? location.hash.replace(/^#\/?$/, "") === "" : location.hash === address || location.hash.startsWith(`${address}/`));
const nav = (address, sign, label, badge) => h("a", { class: "nav", href: address, "aria-current": here(address) ? "page" : null }, icon(sign), h("span", { class: "grow" }, label), badge ? h("span", { class: "badge" }, badge) : "");

function sidebar() {
  const me = state.me, group = (title, run, label, ...list) => h("section", {}, h("header", {}, h("h2", {}, title), run ? button("", run, { icon: title === "People" ? "invite" : "plus", title: label, kind: "quiet" }) : ""), ...list);
  const online = isOnline();
  return h("nav", { class: "sidebar", "aria-label": "Navigation" },
    h("header", { class: "brand" }, h("img", { src: "/icon.svg", alt: "", width: 30, height: 30 }), h("b", { class: "grow" }, "BrainLink"),
      h("span", { class: `link-state${online ? " on" : ""}`, title: online ? "Connected, everything is up to date" : "No connection" }, h("i"), online ? "live" : "offline")),
    h("button", { type: "button", class: "find", onclick: () => openPalette(place?.project) }, icon("search", 16), h("span", { class: "grow" }, "Search"), h("kbd", {}, "Ctrl K")),
    nav("#/", "home", "Home", blocked().length + undecided().length || ""), nav("#/map", "map", "Map"), inApp ? nav("#/messages", "chat", "Messages", unreadPrivate() || "") : "",
    h("div", { class: "sidebar-scroll" },
      group("Projects", newProject, "New project", state.projects.map((p) => {
        const working = state.agents.some((a) => a.project === p.id && a.state === "working"), news = [...state.chats.keys()].filter((c) => (c === `#${p.id}` || c.startsWith(`#${p.id}/`)) && unread(c)).length;
        return h("a", { class: "nav", href: `#/p/${p.id}`, "aria-current": place?.project === p.id ? "page" : null, key: p.id }, tile(p, 24), h("span", { class: "grow" }, p.name || p.id), working ? h("i", { class: "dot live pulse", title: "An agent is working here" }) : "", news ? h("span", { class: "badge soft", title: "New messages" }, news) : "");
      }), state.projects.length ? "" : h("button", { type: "button", class: "nav ghost", onclick: newProject }, icon("plus"), "Create the first project")),
      group("People", me.owner || state.projects.some(mayManage) ? () => invite(place?.project) : null, "Invite someone", state.people.map((p) => {
        const agents = activeAgents().filter((a) => who(a.handle).user === p.name);
        return h("a", { class: "nav", href: `#/team/${p.name}`, "aria-current": here(`#/team/${p.name}`) ? "page" : null, key: p.name }, avatar(p.name, 26, p), h("span", { class: "grow" }, capital(p.name)), stack(agents.map((a) => ({ ...a, name: a.handle })), 18, 4));
      }), state.people.length ? h("a", { class: "nav small", href: "#/team", "aria-current": location.hash === "#/team" ? "page" : null }, icon("team"), "Everyone and their devices")
        : h("button", { type: "button", class: "nav ghost", onclick: () => invite() }, icon("invite"), "Invite the first person"))),
    h("footer", {}, me.user ? h("a", { class: "me", href: `#/team/${me.user}` }, avatar(me.user, 32, { online }), h("span", { class: "grow" }, h("b", {}, capital(me.user)), h("small", {}, me.device)))
      : h("span", { class: "me" }, icon("eye"), h("span", { class: "grow" }, h("b", {}, "Overview"), h("small", {}, "Server page"))),
    state.update.state === "new" ? button("", () => goto("#/settings"), { icon: "update", title: `Version ${state.update.version} is available`, kind: "quiet accent" }) : "",
    button("", () => goto("#/settings"), { icon: "gear", title: "Settings", kind: "quiet" })));
}

function topbar() {
  const open = button("", () => { drawer = true; paint(); }, { icon: "list", title: "Menu", kind: "quiet burger" });
  const p = place.project && projectOf(place.project);
  if (!p) return h("header", { class: "topbar plain" }, open, h("b", {}, view.title));
  const members = p.members.map(([n]) => state.people.find((x) => x.name === n) ?? { name: n });
  const votes = undecided(p.id).length, doing = (state.tasks.get(p.id) ?? []).filter((t) => t.state === "doing").length, news = [...state.chats.keys()].filter((c) => (c === `#${p.id}` || c.startsWith(`#${p.id}/`)) && unread(c)).length;
  return h("header", { class: "topbar", style: tone(p.id) }, open, tile(p, 34), h("h1", {}, p.name || p.id),
    h("nav", { class: "tabs", "aria-label": "Sections of the project" }, Object.entries(TABS).map(([id, [label]]) => h("a", { href: `#/p/${p.id}${id ? `/${id}` : ""}`, "aria-current": place.page === id ? "page" : null }, label,
      id === "chat" && news && place.page !== "chat" ? h("span", { class: "badge soft" }, news) : id === "tasks" && doing ? h("small", {}, doing) : id === "proposals" && votes ? h("span", { class: "badge soft", title: "Your vote is missing" }, votes) : ""))),
    h("span", { class: "grow" }), h("a", { class: "members", href: "#/team", title: "Who is in it" }, stack(members, 28, 4)), mayManage(p) ? button("Invite", () => invite(p.id), { icon: "invite" }) : "",
    button("", projectMenu(p), { icon: "more", title: "More about the project", kind: "quiet" }));
}

function banner() {
  if (inApp && !state.me.connected) return h("p", { class: "banner" }, icon("link", 16), "No connection to the server. What you write is sent later.");
  if (state.online === false) return h("p", { class: "banner" }, icon("link", 16), "The server cannot be reached right now. This page reconnects by itself.");
  if (state.old) return h("p", { class: "banner" }, icon("update", 16), "The server runs an older version. Some things only work once it is updated.");
  return "";
}

// --- start --------------------------------------------------------------------------------------

startFrame(soon);
applyTheme();
addEventListener("hashchange", () => state.phase === "ready" && go());
addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k" && state.phase === "ready") {
    e.preventDefault();
    openPalette(place?.project);
  }
});
watch((event) => {
  view?.hear?.(event);
  soon();
});
if (!inApp && !hasToken()) state.phase = "signin";
paint();
connect(() => {
  state.phase = "signin";
  view = null;
  changed();
});
if (inApp || hasToken()) load().catch((e) => { state.problem = e.message; changed(); });
// Twice a day is plenty, and only while somebody has this open.
setTimeout(checkUpdate, 4000);
setInterval(checkUpdate, 12 * 3600e3);

