// Building blocks that several views share.

import { h, render, tone, who } from "./core.js";

// Lucide icons, https://lucide.dev
const ICONS = {
  home: "M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  chat: "M2.992 16.342a2 2 0 0 1 .094 1.167l-1.065 3.29a1 1 0 0 0 1.236 1.168l3.413-.998a2 2 0 0 1 1.099.092 10 10 0 1 0-4.777-4.719",
  notes: "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2zM14 2v5a1 1 0 0 0 1 1h5M10 9H8M16 13H8M16 17H8",
  map: "M20.341 6.484A10 10 0 0 1 10.266 21.85M3.659 17.516A10 10 0 0 1 13.74 2.152M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0M17 5a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M3 19a2 2 0 1 0 4 0a2 2 0 1 0 -4 0",
  tasks: "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-14a2 2 0 0 1 2 -2zM8 7v7M12 7v4M16 7v9",
  team: "M14 22v-1a3 3 0 0 0-3-3H5a3 3 0 0 0-3 3v1M22 16v-1a3 3 0 0 0-3-3h-4M13 5a3 3 0 1 0 6 0a3 3 0 1 0 -6 0M5 11a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
  gear: "M14 17H5M19 7h-9M14 17a3 3 0 1 0 6 0a3 3 0 1 0 -6 0M4 7a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
  search: "M21 21l-4.34-4.34M3 11a8 8 0 1 0 16 0a8 8 0 1 0 -16 0",
  plus: "M5 12h14M12 5v14",
  bulb: "M15 14c.2-1 .7-1.7 1.5-2.5 1-.9 1.5-2.2 1.5-3.5A6 6 0 0 0 6 8c0 1 .2 2.2 1.5 3.5.7.7 1.3 1.5 1.5 2.5M9 18h6M10 22h4",
  invite: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M5 7a4 4 0 1 0 8 0a4 4 0 1 0 -8 0M19 8L19 14M22 11L16 11",
  folder: "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z",
  down: "M6 9l6 6 6-6",
  right: "M9 18l6-6-6-6",
  left: "M15 18l-6-6 6-6",
  x: "M18 6 6 18M6 6l12 12",
  check: "M20 6 9 17l-5-5",
  minimize: "M5 12h14",
  maximize: "M7 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-10a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2z",
  restore: "M6 9h7a2 2 0 0 1 2 2v7a2 2 0 0 1 -2 2h-7a2 2 0 0 1 -2 -2v-7a2 2 0 0 1 2 -2zM9 5.5A2 2 0 0 1 10.5 5H18a2 2 0 0 1 2 2v7.5a2 2 0 0 1-.5 1.5",
  copy: "M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-10a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2zM4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2",
  send: "M22 12H6M3.1 5.43a1 1 0 0 1 1.28-1.35l17 7a1 1 0 0 1 0 1.84l-17 7a1 1 0 0 1-1.28-1.35l2.5-5.28a3 3 0 0 0 0-2.58z",
  edit: "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497zM15 5l4 4",
  trash: "M10 11v6M14 11v6M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2",
  history: "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5M12 7v5l4 2",
  link: "M9 17H7A5 5 0 0 1 7 7h2M15 7h2a5 5 0 1 1 0 10h-2M8 12L16 12",
  lock: "M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-7a2 2 0 0 1 2 -2zM7 11V7a5 5 0 0 1 10 0v4",
  branch: "M15 6a9 9 0 0 0-9 9V3M15 6a3 3 0 1 0 6 0a3 3 0 1 0 -6 0M3 18a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
  device: "M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1 -2 2h-16a2 2 0 0 1 -2 -2v-10a2 2 0 0 1 2 -2zM8 21L16 21M12 17L12 21",
  laptop: "M18 5a2 2 0 0 1 2 2v8.526a2 2 0 0 0 .212.897l1.068 2.127a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45l1.068-2.127A2 2 0 0 0 4 15.526V7a2 2 0 0 1 2-2zM20.054 15.987H3.946",
  clock: "M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0M12 6v6l4 2",
  alert: "M18 11V6a2 2 0 0 0-2-2 2 2 0 0 0-2 2M14 10V4a2 2 0 0 0-2-2 2 2 0 0 0-2 2v2M10 10.5V6a2 2 0 0 0-2-2 2 2 0 0 0-2 2v8M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15",
  play: "M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z",
  pause: "M15 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1 -1 1h-3a1 1 0 0 1 -1 -1v-16a1 1 0 0 1 1 -1zM6 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1 -1 1h-3a1 1 0 0 1 -1 -1v-16a1 1 0 0 1 1 -1z",
  more: "M11 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M18 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M4 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0",
  update: "M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0M16 12l-4-4-4 4M12 16V8",
  logout: "M16 17l5-5-5-5M21 12H9M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4",
  sun: "M8 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41",
  moon: "M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401",
  auto: "M12 2v2M14.837 16.385a6 6 0 1 1-7.223-7.222c.624-.147.97.66.715 1.248a4 4 0 0 0 5.26 5.259c.589-.255 1.396.09 1.248.715M16 12a4 4 0 0 0-4-4M19 5l-1.256 1.256M20 12h2",
  hash: "M4 9L20 9M4 15L20 15M10 3L8 21M16 3L14 21",
  reply: "M15 10l5 5-5 5M4 4v7a4 4 0 0 0 4 4h12",
  shield: "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z",
  spark: "M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594zM20 2v4M22 4h-4M2 20a2 2 0 1 0 4 0a2 2 0 1 0 -4 0",
  external: "M15 3h6v6M10 14 21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6",
  list: "M3 5h.01M3 12h.01M3 19h.01M8 5h13M8 12h13M8 19h13",
  eye: "M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
  save: "M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7M7 3v4a1 1 0 0 0 1 1h7",
  grip: "M8 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M8 5a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M8 19a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M14 12a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M14 5a1 1 0 1 0 2 0a1 1 0 1 0 -2 0M14 19a1 1 0 1 0 2 0a1 1 0 1 0 -2 0",
  handoff: "M4 22V4a1 1 0 0 1 .4-.8A6 6 0 0 1 8 2c3 0 5 2 7.333 2q2 0 3.067-.8A1 1 0 0 1 20 4v10a1 1 0 0 1-.4.8A6 6 0 0 1 16 16c-3 0-5-2-8-2a6 6 0 0 0-4 1.528",
  focus: "M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3",
  filter: "M12 22a1 1 0 0 1 0-20 10 9 0 0 1 10 9 5 5 0 0 1-5 5h-2.25a1.75 1.75 0 0 0-1.4 2.8l.3.4a1.75 1.75 0 0 1-1.4 2.8zM13 6.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0M17 10.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0M6 12.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0M8 7.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0",
  terminal: "M12 19h8M4 17l6-6-6-6",
};

export function icon(name, size = 18) {
  return h("svg", { class: "icon", viewBox: "0 0 24 24", width: size, height: size, "aria-hidden": "true" }, h("path", { d: ICONS[name] ?? "" }));
}

// --- people and agents -------------------------------------------------------------

// Every kind of agent has its own shape. Its colour is that of its person.
const SHAPES = {
  claude: "M12 3v18M3 12h18M5.6 5.6l12.8 12.8M18.4 5.6L5.6 18.4",
  codex: "M12 3l7.8 4.5v9L12 21l-7.8-4.5v-9zM12 9.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5",
  opencode: "M9 4H5v16h4M15 4h4v16h-4M12 9v6",
};

/// `about`: `{ online }` for a person, `{ state }` for an agent.
export function avatar(handle, size = 32, about = {}) {
  const w = who(handle);
  const style = { ...tone(w.user), "--size": `${size}px` };
  if (!w.kind) {
    return h("span", { class: `avatar${about.online ? " online" : ""}`, style, title: about.title ?? w.name }, w.name.slice(0, size < 30 ? 1 : 2));
  }
  const mark = h("svg", { viewBox: "0 0 24 24", "aria-hidden": "true" }, h("path", { d: SHAPES[w.kind] ?? "M12 4l2.2 5.8L20 12l-5.8 2.2L12 20l-2.2-5.8L4 12l5.8-2.2z" }));
  return h("span", { class: `avatar agent ${about.state ?? ""}`, style, title: about.title ?? `${w.name} of ${w.person}` }, mark);
}

/// "Claude" with its person in small letters, or just the person.
export function name(handle) {
  const w = who(handle);
  return h("span", { class: "name", title: w.handle }, h("b", {}, w.name), w.kind ? h("span", {}, w.person) : "");
}

export function stack(names, size = 26, max = 5) {
  return h("span", { class: "stack" }, names.slice(0, max).map((n) => avatar(n.name ?? n, size, n)),
    names.length > max ? h("span", { class: "avatar more", style: { "--size": `${size}px` } }, `+${names.length - max}`) : "");
}

/// A project: a tile in its colours.
export function tile(project, size = 32) {
  return h("span", { class: "tile", style: { ...tone(project.id), "--size": `${size}px` }, "aria-hidden": "true" }, (project.name || project.id).slice(0, 1).toUpperCase());
}

// --- controls ------------------------------------------------------------------------

export function button(label, run, { icon: sign, kind = "", title, disabled, type = "button", key } = {}) {
  return h("button", { class: `button ${kind}${label ? "" : " bare"}`, type, title: title ?? null, "aria-label": label ? null : title, disabled, onclick: run, key },
    sign ? icon(sign, label ? 16 : 18) : "", label);
}

export const goto = (address) => { location.hash = address; };
export const empty = (sign, title, text, ...more) => h("div", { class: "empty" }, icon(sign, 30), h("h3", {}, title), h("p", {}, text), ...more);

/// Shares of a whole: open, doing, blocked, done.
export const STATES = { open: "Open", doing: "In progress", blocked: "Waiting", done: "Done" };
export function progress(tasks) {
  const [open, doing, stuck, done] = tasks, total = open + doing + stuck + done;
  const part = (n, kind) => (n ? h("i", { class: kind, style: { "flex-grow": n }, title: `${n} ${STATES[kind].toLowerCase()}` }) : "");
  return h("div", { class: "progress", role: "img", "aria-label": `${done} of ${total} tasks done` },
    total ? [part(done, "done"), part(doing, "doing"), part(stuck, "blocked"), part(open, "open")] : "");
}

/// Days as small bars, today on the right.
export function bars(days) {
  const top = Math.max(4, ...days);
  return h("div", { class: "bars", role: "img", "aria-label": "Activity of the last three weeks" }, days.map((n, i) => {
    const date = new Date(Date.now() - (days.length - 1 - i) * 864e5).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
    return h("i", { class: n ? "" : "none", style: { height: `${n ? 18 + (82 * n) / top : 8}%` }, title: `${date}: ${n} ${n === 1 ? "change" : "changes"}` });
  }));
}

export function segmented(options, value, choose, label) {
  return h("div", { class: "segmented", role: "radiogroup", "aria-label": label }, Object.entries(options).map(([id, text]) =>
    h("button", { type: "button", role: "radio", "aria-checked": String(id === value), onclick: () => choose(id) }, text)));
}

let toastCount = 0;
export function toast(text, bad = false) {
  const box = document.getElementById("toasts");
  const note = h("div", { class: `toast${bad ? " bad" : ""}`, key: ++toastCount }, icon(bad ? "alert" : "check", 16), h("span", {}, text));
  box.append(note);
  setTimeout(() => {
    note.classList.add("gone");
    setTimeout(() => note.remove(), 300);
  }, bad ? 7000 : 3200);
}

/// Runs something the user asked for, and says so if it fails.
export const attempt = (run) => async (event) => {
  event?.preventDefault?.();
  try {
    return await run(event);
  } catch (e) {
    toast(e.message, true);
  }
};

export async function copy(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Without HTTPS the page has no clipboard, but the old way still works.
    const area = h("textarea", { class: "offscreen", value: text, readonly: true });
    (document.querySelector("dialog[open]") ?? document.body).append(area);
    area.select();
    document.execCommand("copy");
    area.remove();
  }
  toast("Copied");
}

export const snippet = (text) => h("div", { class: "snippet" }, h("code", {}, text), button("", () => copy(text), { icon: "copy", title: "Copy", kind: "quiet" }));

/// Open windows. They are painted again when something changes.
export const dialogs = new Set();

/// Opens a window in front of the page. `build(close, paint)` returns its
/// content and is called again by `paint`.
export function dialog(title, build, { wide = false, closed = () => {} } = {}) {
  const body = h("div", { class: "dialog-body" });
  const box = h("dialog", { class: wide ? "wide" : "", "aria-label": title },
    h("header", {}, h("h2", {}, title), button("", () => close(), { icon: "x", title: "Close", kind: "quiet" })), body);
  const close = () => box.close();
  const paint = () => render(body, build(close, paint));
  dialogs.add(paint);
  box.addEventListener("close", () => {
    dialogs.delete(paint);
    box.remove();
    closed();
  });
  // A click on the darkened page closes it, like everywhere else.
  box.addEventListener("pointerdown", (e) => { if (e.target === box) close(); });
  document.body.append(box);
  paint();
  box.showModal();
  (body.querySelector("[autofocus], input, textarea") ?? box).focus();
  return close;
}

export function confirm(title, text, label, run) {
  dialog(title, (close) => [h("p", {}, text), h("footer", {}, button("Cancel", close),
    button(label, attempt(async () => { await run(); close(); }), { kind: "danger" }))]);
}

/// A list of choices below a button.
export function menu(event, items) {
  document.querySelector(".menu")?.remove();
  const at = event.currentTarget.getBoundingClientRect();
  const box = h("div", { class: "menu", role: "menu" }, items.filter(Boolean).map((item) => h("button", {
    type: "button", role: "menuitem", class: item.danger ? "danger" : "",
    onclick: () => { shut(); item.run(); },
  }, item.icon ? icon(item.icon, 16) : "", item.label)));
  const shut = () => { box.remove(); removeEventListener("pointerdown", outside, true); removeEventListener("keydown", key, true); };
  const outside = (e) => { if (!box.contains(e.target)) shut(); };
  const key = (e) => { if (e.key === "Escape") { e.stopPropagation(); shut(); } };
  document.body.append(box);
  const { width, height } = box.getBoundingClientRect();
  box.style.left = `${Math.max(8, Math.min(at.right - width, innerWidth - width - 8))}px`;
  box.style.top = `${at.bottom + height + 8 > innerHeight ? at.top - height - 6 : at.bottom + 6}px`;
  addEventListener("pointerdown", outside, true);
  addEventListener("keydown", key, true);
  box.querySelector("button")?.focus();
}
