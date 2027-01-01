// The frame around everything: navigation, addresses, and when to paint.

import { hasToken, inApp } from "./api.js";
import { capital, h, render, tone, who } from "./core.js";
import { activeAgents, blocked, changed, connect, isOnline, load, mayManage, privateChats, project as projectOf, state, unread, watch } from "./store.js";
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
import { invite, newProject, teamView } from "./people.js";
import { openPalette } from "./palette.js";

const app = document.getElementById("app");
const PAGES = { "": homeView, karte: mapView, team: teamView, privat: chatView, einstellungen: settingsView };
const TABS = { "": ["Überblick", projectView], chat: ["Chat", chatView], notizen: ["Notizen", notesView], karte: ["Karte", mapView], aufgaben: ["Aufgaben", tasksView] };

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

let waiting = false;
function paint() {
  waiting = false;
  if (state.phase !== "ready") {
    frameTitle("BrainLink");
    return render(app, enterView());
  }
  if (!view) return go();
  const badge = privateChats().filter((m) => unread(m.conv)).length + blocked().length;
  document.title = `${badge ? `(${badge}) ` : ""}${view.title} · BrainLink`;
  frameTitle(document.title);
  render(app, h("div", { class: `shell${drawer ? " drawer" : ""}`, key: "shell" }, sidebar(), h("div", { class: "scrim", onclick: () => { drawer = false; paint(); } }),
    h("div", { class: "stage-area" }, topbar(), banner(), h("main", { key: view.key, class: view.full ? "full" : "", tabindex: -1 }, view.render()))));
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
  const me = state.me, group = (title, run, label, ...list) => h("section", {}, h("header", {}, h("h2", {}, title), run ? button("", run, { icon: title === "Leute" ? "invite" : "plus", title: label, kind: "quiet" }) : ""), ...list);
  const online = isOnline();
  return h("nav", { class: "sidebar", "aria-label": "Navigation" },
    h("header", { class: "brand" }, h("img", { src: "/icon.svg", alt: "", width: 30, height: 30 }), h("b", { class: "grow" }, "BrainLink"),
      h("span", { class: `link-state${online ? " on" : ""}`, title: online ? "Verbunden, alles ist aktuell" : "Keine Verbindung" }, h("i"), online ? "live" : "offline")),
    h("button", { type: "button", class: "find", onclick: () => openPalette(place?.project) }, icon("search", 16), h("span", { class: "grow" }, "Suchen"), h("kbd", {}, "Strg K")),
    nav("#/", "home", "Start", blocked().length || ""), nav("#/karte", "map", "Karte"), inApp ? nav("#/privat", "chat", "Privat", privateChats().filter((m) => unread(m.conv)).length || "") : "",
    h("div", { class: "sidebar-scroll" },
      group("Projekte", newProject, "Neues Projekt", state.projects.map((p) => {
        const working = state.agents.some((a) => a.project === p.id && a.state === "working"), news = [...state.chats.keys()].filter((c) => (c === `#${p.id}` || c.startsWith(`#${p.id}/`)) && unread(c)).length;
        return h("a", { class: "nav", href: `#/p/${p.id}`, "aria-current": place?.project === p.id ? "page" : null, key: p.id }, tile(p, 24), h("span", { class: "grow" }, p.name || p.id), working ? h("i", { class: "dot live pulse", title: "Hier arbeitet gerade ein Agent" }) : "", news ? h("span", { class: "badge soft", title: "Neue Nachrichten" }, news) : "");
      }), state.projects.length ? "" : h("button", { type: "button", class: "nav ghost", onclick: newProject }, icon("plus"), "Erstes Projekt anlegen")),
      group("Leute", me.owner || state.projects.some(mayManage) ? () => invite(place?.project) : null, "Jemanden einladen", state.people.map((p) => {
        const agents = activeAgents().filter((a) => who(a.handle).user === p.name);
        return h("a", { class: "nav", href: `#/team/${p.name}`, "aria-current": here(`#/team/${p.name}`) ? "page" : null, key: p.name }, avatar(p.name, 26, p), h("span", { class: "grow" }, capital(p.name)), stack(agents.map((a) => ({ ...a, name: a.handle })), 18, 4));
      }), state.people.length ? h("a", { class: "nav small", href: "#/team", "aria-current": location.hash === "#/team" ? "page" : null }, icon("team"), "Alle und ihre Geräte")
        : h("button", { type: "button", class: "nav ghost", onclick: () => invite() }, icon("invite"), "Erste Person einladen"))),
    h("footer", {}, me.user ? h("a", { class: "me", href: `#/team/${me.user}` }, avatar(me.user, 32, { online }), h("span", { class: "grow" }, h("b", {}, capital(me.user)), h("small", {}, me.device)))
      : h("span", { class: "me" }, icon("eye"), h("span", { class: "grow" }, h("b", {}, "Übersicht"), h("small", {}, "Server-Seite"))),
    state.update.state === "new" ? button("", () => goto("#/einstellungen"), { icon: "update", title: `Version ${state.update.version} ist da`, kind: "quiet accent" }) : "",
    button("", () => goto("#/einstellungen"), { icon: "gear", title: "Einstellungen", kind: "quiet" })));
}

function topbar() {
  const open = button("", () => { drawer = true; paint(); }, { icon: "list", title: "Menü", kind: "quiet burger" });
  const p = place.project && projectOf(place.project);
  if (!p) return h("header", { class: "topbar plain" }, open, h("b", {}, view.title));
  const members = p.members.map(([n]) => state.people.find((x) => x.name === n) ?? { name: n });
  const doing = (state.tasks.get(p.id) ?? []).filter((t) => t.state === "doing").length, news = [...state.chats.keys()].filter((c) => (c === `#${p.id}` || c.startsWith(`#${p.id}/`)) && unread(c)).length;
  return h("header", { class: "topbar", style: tone(p.id) }, open, tile(p, 34), h("h1", {}, p.name || p.id),
    h("nav", { class: "tabs", "aria-label": "Bereiche des Projekts" }, Object.entries(TABS).map(([id, [label]]) => h("a", { href: `#/p/${p.id}${id ? `/${id}` : ""}`, "aria-current": place.page === id ? "page" : null }, label,
      id === "chat" && news && place.page !== "chat" ? h("span", { class: "badge soft" }, news) : id === "aufgaben" && doing ? h("small", {}, doing) : ""))),
    h("span", { class: "grow" }), h("a", { class: "members", href: "#/team", title: "Wer dabei ist" }, stack(members, 28, 4)), mayManage(p) ? button("Einladen", () => invite(p.id), { icon: "invite" }) : "",
    button("", projectMenu(p), { icon: "more", title: "Mehr zum Projekt", kind: "quiet" }));
}

function banner() {
  if (inApp && !state.me.connected) return h("p", { class: "banner" }, icon("link", 16), "Keine Verbindung zum Server. Was du schreibst, wird nachgereicht.");
  if (state.online === false) return h("p", { class: "banner" }, icon("link", 16), "Der Server ist gerade nicht erreichbar. Die Seite verbindet sich von selbst neu.");
  if (state.old) return h("p", { class: "banner" }, icon("update", 16), "Der Server läuft mit einer älteren Version. Verknüpfungen und Verlauf gibt es, sobald er aktualisiert ist.");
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

