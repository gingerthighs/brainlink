// Settings of this PC, or of the server on its web page.

import { ask, forget, inApp, local } from "./api.js";
import { h, outside } from "./core.js";
import { frame, setFrame } from "./frame.js";
import { changed, state } from "./store.js";
import { attempt, button, segmented, snippet, toast } from "./parts.js";

// --- look ----------------------------------------------------------------------------

const THEME = "brainlink-theme";
export const theme = () => localStorage.getItem(THEME) ?? "auto";
const lightSystem = matchMedia("(prefers-color-scheme: light)");

export function applyTheme() {
  const light = theme() === "light" || (theme() === "auto" && lightSystem.matches);
  document.documentElement.dataset.theme = light ? "light" : "dark";
  dispatchEvent(new Event("themechange"));
  if (inApp) local("theme", { dark: !light }).catch(() => {});
}
lightSystem.addEventListener("change", applyTheme);

export function setTheme(value) {
  localStorage.setItem(THEME, value);
  applyTheme();
  changed();
}

// --- versions --------------------------------------------------------------------------

const newer = (a, b) => {
  const [x, y] = [a, b].map((v) => v.replace(/^v/, "").split(".").map(Number));
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] > y[i];
  return false;
};

/// The app asks its program, the page asks GitHub itself: the server needs no
/// access to the internet.
export async function checkUpdate(loud) {
  state.update = { ...state.update, state: "checking" };
  changed();
  try {
    if (inApp) {
      const [version, url] = (await local("update_check")).text.split("\n");
      state.update = { state: version ? "new" : "current", version, url };
    } else {
      state.server = await ask("server");
      const res = await fetch(`https://api.github.com/repos/${state.server.repo}/releases/latest`);
      if (!res.ok) throw new Error("GitHub does not answer.");
      const release = await res.json(), version = release.tag_name.replace(/^v/, "");
      state.update = { state: newer(version, state.server.version) ? "new" : "current", version, url: release.html_url };
    }
  } catch (e) {
    state.update = { state: "unknown" };
    if (loud) toast(`Could not look for updates: ${e.message}`, true);
  }
  changed();
}

export const installUpdate = attempt(async () => {
  state.update = { ...state.update, state: "installing" };
  changed();
  try {
    await local("update");
  } catch (e) {
    state.update = { ...state.update, state: "new" };
    changed();
    throw e;
  }
});

const size = (bytes) => (bytes > 1e6 ? `${(bytes / 1e6).toLocaleString("en", { maximumFractionDigits: 1 })} MB` : `${Math.ceil(bytes / 1e3)} KB`);
const since = (seconds) => (seconds > 172800 ? `${Math.floor(seconds / 86400)} days` : seconds > 7200 ? `${Math.floor(seconds / 3600)} hours` : `${Math.max(1, Math.floor(seconds / 60))} minutes`);

// --- the page -----------------------------------------------------------------------------

const AGENTS = { claude: "Claude Code", codex: "Codex", opencode: "OpenCode" };

export function settingsView() {
  let agents = null, busy = "", paint = () => {};
  const loadAgents = () => local("agents").then((res) => { agents = res.agents; paint(); }, () => { agents = []; paint(); });
  if (inApp) loadAgents();
  else ask("server").then((server) => { state.server = server; paint(); }, () => {});
  if (state.update.state === "unknown") checkUpdate();

  const row = (title, text, ...more) => h("div", { class: "setting" }, h("div", { class: "grow" }, h("b", {}, title), text ? h("p", { class: "weak" }, text) : ""), ...more);
  const connect = (id, on) => attempt(async () => {
    busy = id;
    paint();
    try {
      await local("setup", { agent: id, remove: !on });
      toast(on ? `${AGENTS[id]} is connected. Restart running sessions once.${id === "codex" ? " Open /hooks in Codex once and allow them." : ""}` : `${AGENTS[id]} is disconnected.`);
    } finally {
      busy = "";
      await loadAgents();
    }
  });

  function version() {
    const u = state.update, now = inApp ? state.me.version : state.server?.version;
    const text = { checking: "Looking for updates…", current: "You have the newest version.", new: `Version ${u.version} is available.`, installing: `Installing version ${u.version}…`, unknown: "Could not check for updates." }[u.state];
    return h("section", { class: `card${u.state === "new" ? " glow" : ""}` }, h("h2", {}, "Version"),
      row(`BrainLink ${now ?? "…"}`, [text, u.state === "new" ? [" ", outside(u.url, "What is new?")] : ""],
        u.state === "new" && inApp ? button("Update now", installUpdate, { icon: "update", kind: "primary" })
          : button("Check for updates", () => checkUpdate(true), { disabled: u.state === "checking" || u.state === "installing" })),
      u.state === "new" && !inApp ? [h("p", {}, "Click “Update” in Arcane, Portainer and the like, or in the folder with ", h("code", {}, "docker-compose.yml"), ":"), snippet("docker compose pull && docker compose up -d")] : "");
  }

  return {
    title: "Settings",
    paints: (run) => { paint = run; },
    render: () => h("div", { class: "page narrow" }, h("header", { class: "page-head" }, h("h1", {}, "Settings")),
      h("section", { class: "card" }, h("h2", {}, "Look"), row("Colours", null, segmented({ auto: "Like the system", light: "Light", dark: "Dark" }, theme(), setTheme, "Colours")),
        inApp ? row("Title bar", "The window opens again when you switch.", segmented({ system: "From the system", own: "From BrainLink" }, frame(), (value) => attempt(() => setFrame(value))(), "Title bar")) : ""),
      inApp ? [
        h("section", { class: "card" }, h("h2", {}, "Agents on this PC"), h("p", { class: "weak" }, "Connected agents read and write here by themselves."),
          agents == null ? h("div", { class: "skeleton" }) : agents.length ? agents.map((a) => row(AGENTS[a.id] ?? a.id, a.connected ? "connected" : a.found ? "found, not connected yet" : "not installed",
            a.found || a.connected ? button(a.connected ? "Disconnect" : "Connect", connect(a.id, !a.connected), { kind: a.connected ? "" : "primary", disabled: busy === a.id }) : "")) : h("p", { class: "weak" }, "Found no agent that BrainLink knows.")),
        h("section", { class: "card" }, h("h2", {}, "This PC"),
          row(state.me.device, state.me.connected ? `connected${{ direct: ", direct", relay: ", through a relay" }[state.me.path] ?? ""}${state.me.rtt_ms ? `, ${state.me.rtt_ms} ms` : ""}` : "offline, changes are sent later", h("i", { class: `dot ${state.me.connected ? "live" : "blocked"}` })),
          row("Folder of the notes", state.me.vault, button("Open", attempt(() => local("open")), { icon: "folder" })))]
        : h("section", { class: "card" }, h("h2", {}, "Server"), state.server ? [row("Running for", since(state.server.uptime)), row("Database", size(state.server.bytes))] : h("div", { class: "skeleton" }),
          row("Password of this page", ["Show or change it on the server with ", h("code", {}, "docker exec brainlink brainlink-server password")]), row("This page", "Signed in with this browser.", button("Sign out", forget, { icon: "logout" }))),
      version()),
  };
}

