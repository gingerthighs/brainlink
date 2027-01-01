// The title bar of the app, for everyone who does not want that of the system.

import { inApp, local, onFrame } from "./api.js";
import { h, render } from "./core.js";
import { icon } from "./parts.js";

/// The program says what the window has before the page starts.
let now = window.brainlinkFrame ?? { own: false, maximized: false }, title = "", changed = () => {};
const box = document.getElementById("frame");

export const frame = () => (now.own ? "own" : "system");
/// The program opens the window again with the other title bar.
export const setFrame = (value) => local("frame", { own: value === "own" });

const act = (what) => local("window", { act: what }).catch(() => {});
const control = (what, sign, label) => h("button", { type: "button", class: what, title: label, "aria-label": label, onclick: () => act(what) }, icon(sign, 16));

/// The second press of a double click must not start to move the window.
function press(event) {
  if (event.button !== 0 || event.target.closest("button")) return;
  event.preventDefault();
  act(event.detail === 2 ? "maximize" : "drag");
}

function paint() {
  document.documentElement.dataset.frame = frame();
  render(box, now.own ? [
    h("header", { class: "title-bar", onmousedown: press }, h("span", {}, title),
      control("minimize", "minimize", "Fenster minimieren"),
      now.maximized ? control("maximize", "restore", "Fenster verkleinern") : control("maximize", "maximize", "Fenster maximieren"),
      control("close", "x", "Fenster schließen")),
    now.maximized ? "" : ["n", "e", "s", "w", "ne", "se", "sw", "nw"].map((edge) =>
      h("i", { class: `edge ${edge}`, onmousedown: (e) => { if (e.button === 0) { e.preventDefault(); act(edge); } } })),
  ] : "");
}

export function startFrame(run) {
  if (!inApp) return;
  changed = run;
  onFrame((next) => { now = next; paint(); changed(); });
  // While the system moves the window, the page does not hear that the button
  // was released. It then leaves out the next `pointerdown`, so add that one.
  // After a touch, `mousedown` comes later than `pointerup`, and is not alone.
  let heard = false;
  addEventListener("pointerdown", () => { heard = true; }, true);
  addEventListener("mousedown", (e) => {
    if (now.own && !heard && e.button === 0) {
      const { clientX, clientY } = e;
      e.target.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, composed: true, clientX, clientY, button: 0, buttons: 1, pointerId: 1, pointerType: "mouse", isPrimary: true }));
    }
    heard = false;
  }, true);
  // An open dialog lies over everything, but the title bar still works.
  const above = (e) => now.own && e.target.nodeName === "DIALOG" && e.clientY < box.offsetHeight;
  const under = (e) => [...box.querySelectorAll("button")].find((b) => {
    const { left, right } = b.getBoundingClientRect();
    return e.clientX >= left && e.clientX < right;
  });
  addEventListener("pointerdown", (e) => { if (above(e)) e.stopImmediatePropagation(); }, true);
  addEventListener("mousedown", (e) => { if (above(e) && !under(e)) press(e); }, true);
  addEventListener("click", (e) => { if (above(e)) under(e)?.click(); }, true);
  paint();
}

export function frameTitle(text) {
  if (text === title) return;
  title = text;
  if (inApp) paint();
}
