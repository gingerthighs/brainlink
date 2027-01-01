// The first thing somebody sees: a welcome with an invitation in the app, the
// password on the web page.

import { inApp, local, signIn } from "./api.js";
import { h } from "./core.js";
import { attempt, button, toast } from "./parts.js";
import { load, state } from "./store.js";

/// Lines and dots behind the card, always the same, without any data.
function backdrop() {
  const dots = Array.from({ length: 34 }, (_, i) => {
    const a = i * 2.399963, r = 90 + Math.sqrt(i / 34) * 620;
    return [800 + Math.cos(a) * r * 1.25, 450 + Math.sin(a) * r * 0.72, 2 + (i * 7) % 5];
  });
  const lines = dots.flatMap(([x, y], i) => dots.slice(i + 1).filter(([u, v]) => Math.hypot(u - x, v - y) < 190).map(([u, v]) => `M${x.toFixed(0)} ${y.toFixed(0)}L${u.toFixed(0)} ${v.toFixed(0)}`)).join("");
  const stars = dots.map(([x, y, r]) => `M${(x - r).toFixed(0)} ${y.toFixed(0)}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0`).join("");
  return h("svg", { class: "backdrop", viewBox: "0 0 1600 900", preserveAspectRatio: "xMidYMid slice", "aria-hidden": "true", key: "backdrop" }, h("path", { class: "line", d: lines }), h("path", { class: "stars", d: stars }));
}

const frame = (...content) => h("div", { class: "enter", key: "enter" }, backdrop(), h("main", { class: "enter-card" }, h("img", { src: "/icon.svg", alt: "", width: 56, height: 56 }), ...content));

export function enterView() {
  if (state.phase === "start") {
    return state.problem
      ? frame(h("h1", {}, "Something is stuck"), h("p", { class: "weak" }, state.problem), button("Try again", attempt(load), { kind: "primary big" }))
      : frame(h("p", { class: "weak" }, "One moment…"));
  }
  if (!inApp) {
    return frame(h("h1", {}, "Welcome back"), h("p", { class: "weak" }, "Sign in with the password of the server."),
      h("form", { onsubmit: attempt(async (e) => {
        e.preventDefault();
        await signIn(e.target.querySelector("input").value);
        await load();
      }) }, h("input", { type: "password", "aria-label": "Password", placeholder: "Password", autocomplete: "current-password", required: true, autofocus: true }), button("Sign in", null, { kind: "primary big", type: "submit" })),
      h("p", { class: "hint" }, "It is in the log of the server, or: ", h("code", {}, "brainlink-server password")));
  }
  let code = "";
  return frame(h("h1", {}, "Welcome to BrainLink"), h("p", { class: "weak" }, "A shared memory for you, your people and your agents. Paste the invitation you were sent."),
    h("form", { onsubmit: attempt(async (e) => {
      e.preventDefault();
      const [area, device, agents] = e.target.querySelectorAll("textarea, input");
      // People paste the whole message, the code is somewhere inside.
      code = area.value.match(/brain1[\w-]+/)?.[0] ?? area.value.trim();
      await local("join", { code, device: device.value.trim() || state.me.device || "PC" });
      if (agents.checked) await local("setup").catch((e) => toast(e.message, true));
      await load();
    }) }, h("textarea", { rows: 4, "aria-label": "Invitation", placeholder: "Paste the invitation here", required: true, autofocus: true, spellcheck: "false" }),
    h("label", {}, "What should this PC be called?", h("input", { value: state.me.device ?? "", maxlength: 40, placeholder: "for example laptop" })),
    h("label", { class: "check" }, h("input", { type: "checkbox", checked: true }), h("span", {}, "Connect agents", h("small", {}, "Claude Code, Codex and OpenCode on this PC"))), button("Get started", null, { kind: "primary big", type: "submit" })));
}
