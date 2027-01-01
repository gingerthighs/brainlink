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
      if (!res.ok) throw new Error("GitHub antwortet nicht.");
      const release = await res.json(), version = release.tag_name.replace(/^v/, "");
      state.update = { state: newer(version, state.server.version) ? "new" : "current", version, url: release.html_url };
    }
  } catch (e) {
    state.update = { state: "unknown" };
    if (loud) toast(`Nach Updates suchen ging nicht: ${e.message}`, true);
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

const size = (bytes) => (bytes > 1e6 ? `${(bytes / 1e6).toLocaleString("de", { maximumFractionDigits: 1 })} MB` : `${Math.ceil(bytes / 1e3)} KB`);
const since = (seconds) => (seconds > 172800 ? `${Math.floor(seconds / 86400)} Tagen` : seconds > 7200 ? `${Math.floor(seconds / 3600)} Stunden` : `${Math.max(1, Math.floor(seconds / 60))} Minuten`);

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
      toast(on ? `${AGENTS[id]} ist verbunden. Laufende Sitzungen einmal neu starten.${id === "codex" ? " In Codex einmal /hooks öffnen und erlauben." : ""}` : `${AGENTS[id]} ist getrennt.`);
    } finally {
      busy = "";
      await loadAgents();
    }
  });

  function version() {
    const u = state.update, now = inApp ? state.me.version : state.server?.version;
    const text = { checking: "Sucht nach Updates …", current: "Du hast die neueste Version.", new: `Version ${u.version} ist da.`, installing: `Version ${u.version} wird installiert …`, unknown: "Ob es ein Update gibt, ließ sich nicht prüfen." }[u.state];
    return h("section", { class: `card${u.state === "new" ? " glow" : ""}` }, h("h2", {}, "Version"),
      row(`BrainLink ${now ?? "…"}`, [text, u.state === "new" ? [" ", outside(u.url, "Was ist neu?")] : ""],
        u.state === "new" && inApp ? button("Jetzt aktualisieren", installUpdate, { icon: "update", kind: "primary" })
          : button("Nach Updates suchen", () => checkUpdate(true), { disabled: u.state === "checking" || u.state === "installing" })),
      u.state === "new" && !inApp ? [h("p", {}, "In Arcane, Portainer und Co. auf „Aktualisieren“ klicken, oder im Ordner mit der ", h("code", {}, "docker-compose.yml"), ":"), snippet("docker compose pull && docker compose up -d")] : "");
  }

  return {
    title: "Einstellungen",
    paints: (run) => { paint = run; },
    render: () => h("div", { class: "page narrow" }, h("header", { class: "page-head" }, h("h1", {}, "Einstellungen")),
      h("section", { class: "card" }, h("h2", {}, "Aussehen"), row("Farben", null, segmented({ auto: "Wie das System", light: "Hell", dark: "Dunkel" }, theme(), setTheme, "Farben")),
        inApp ? row("Titelleiste", "Beim Umschalten öffnet sich das Fenster kurz neu.", segmented({ system: "Vom System", own: "Von BrainLink" }, frame(), (value) => attempt(() => setFrame(value))(), "Titelleiste")) : ""),
      inApp ? [
        h("section", { class: "card" }, h("h2", {}, "Agents auf diesem PC"), h("p", { class: "weak" }, "Verbundene Agents lesen und schreiben hier von selbst mit."),
          agents == null ? h("div", { class: "skeleton" }) : agents.length ? agents.map((a) => row(AGENTS[a.id] ?? a.id, a.connected ? "verbunden" : a.found ? "gefunden, noch nicht verbunden" : "nicht installiert",
            a.found || a.connected ? button(a.connected ? "Trennen" : "Verbinden", connect(a.id, !a.connected), { kind: a.connected ? "" : "primary", disabled: busy === a.id }) : "")) : h("p", { class: "weak" }, "Keinen bekannten Agent gefunden.")),
        h("section", { class: "card" }, h("h2", {}, "Dieser PC"),
          row(state.me.device, state.me.connected ? `verbunden${{ direct: ", direkt", relay: ", über einen Vermittler" }[state.me.path] ?? ""}${state.me.rtt_ms ? `, ${state.me.rtt_ms} ms` : ""}` : "offline, Änderungen werden nachgereicht", h("i", { class: `dot ${state.me.connected ? "live" : "blocked"}` })),
          row("Ordner der Notizen", state.me.vault, button("Öffnen", attempt(() => local("open")), { icon: "folder" })))]
        : h("section", { class: "card" }, h("h2", {}, "Server"), state.server ? [row("Läuft seit", since(state.server.uptime)), row("Datenbank", size(state.server.bytes))] : h("div", { class: "skeleton" }),
          row("Passwort dieser Seite", ["Zeigen oder ändern auf dem Server mit ", h("code", {}, "docker exec brainlink brainlink-server password")]), row("Diese Seite", "In diesem Browser angemeldet.", button("Abmelden", forget, { icon: "logout" }))),
      version()),
  };
}

