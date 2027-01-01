// The notes as a constellation in space: every note is a star, every mention a
// line. Drawn by hand on a canvas, so it needs no library and no graphics card.

import { ago, h, markdown, noteName, plural, tone, toneColor, who } from "./core.js";
import { state, watch, neighbours } from "./store.js";
import { avatar, button, empty, goto, icon, name, segmented } from "./parts.js";
import { address, links, readNote } from "./notes.js";

const calmMotion = matchMedia("(prefers-reduced-motion: reduce)");
/// Nobody has touched it for this long: it stands still and costs nothing.
const REST = 20000;

/// Neighbouring folders must not look alike, so these follow the order of the folders.
const FOLDERS = ["#f2859b", "#f5bb4b", "#4fb3f0", "#3cc79a", "#c98bf5", "#ff9a6b", "#a5cf5a", "#7f93ff"];

const places = new Map();
const random = (text) => {
  let n = 2166136261;
  for (const c of text) n = Math.imul(n ^ c.codePointAt(0), 16777619);
  return () => {
    n = Math.imul(n ^ (n >>> 15), 2246822519) ^ Math.imul(n ^ (n >>> 13), 3266489917);
    return ((n ^= n >>> 16) >>> 0) / 4294967296;
  };
};
/// Evenly spread points on a ball.
const spread = (i, n, r) => {
  if (n < 2) return [0, 0, 0];
  const y = 1 - (2 * (i + 0.5)) / n, ring = Math.sqrt(1 - y * y), a = i * 2.399963;
  return [Math.cos(a) * ring * r, y * r * 0.8, Math.sin(a) * ring * r];
};
/// `a` with a share of `b`. Canvas gradients do not understand CSS mixtures everywhere.
const mix = (a, b, share) => {
  const part = (hex, i) => parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16);
  return `#${[0, 1, 2].map((i) => Math.round(part(a, i) * (1 - share) + part(b, i) * share).toString(16).padStart(2, "0")).join("")}`;
};
const folderOf = (node) => (node.path.includes("/") ? node.path.split("/")[0] : "");

export class Sky {
  /// `still` is the small version on other pages: it turns, but is no tool.
  constructor(canvas, { project = null, still = false, pick = () => {}, hover = () => {} } = {}) {
    Object.assign(this, { canvas, project, still, pick, hover, near: true, colour: "folder", until: Infinity, query: "" });
    this.pen = canvas.getContext("2d");
    this.view = { yaw: 0.6, pitch: -0.25, zoom: 1, x: 0, y: 0, z: 0 };
    this.goal = null;
    this.mid = [0, 0, 0];
    this.wide = this.high = 100;
    /// Keeps everything in the frame while it turns, until somebody zooms.
    this.fit = { s: 1, x: 0, y: 0 };
    this.free = false;
    this.spin = { yaw: 0, pitch: 0 };
    this.stars = [];
    this.lines = [];
    this.waves = [];
    this.heat = 0;
    this.touched = performance.now();
    this.glows = new Map();
    this.size = new ResizeObserver(() => this.resize());
    this.size.observe(canvas);
    this.seen = new IntersectionObserver(([entry]) => {
      this.visible = entry.isIntersecting;
      this.wake();
    });
    this.seen.observe(canvas);
    this.theme = matchMedia("(prefers-color-scheme: light)");
    this.recolour = () => { this.glows.clear(); this.ink = null; this.wake(); };
    this.theme.addEventListener("change", this.recolour);
    addEventListener("themechange", this.recolour);
    this.listen();
  }

  end() {
    this.size.disconnect();
    this.seen.disconnect();
    this.theme.removeEventListener("change", this.recolour);
    removeEventListener("themechange", this.recolour);
    this.visible = false;
  }

  // --- data ----------------------------------------------------------------------

  feed(graph) {
    const old = new Map(this.stars.map((s) => [s.id, s]));
    const at = new Map();
    this.stars = [];
    graph.nodes.forEach((node, i) => {
      if (this.project && node.project !== this.project) return;
      const id = `${node.project}/${node.path}`, folder = folderOf(node);
      const star = old.get(id) ?? { id, alpha: 0 };
      Object.assign(star, { node, folder, degree: 0, friends: new Set(), group: this.project ? folder : `${node.project}/${folder}` });
      at.set(i, star);
      this.stars.push(star);
    });
    this.lines = [];
    for (const l of graph.links) {
      const a = at.get(l.a), b = at.get(l.b);
      if (!a || !b) continue;
      this.lines.push({ a, b, near: l.near });
      if (!l.near) { a.degree++; b.degree++; }
      a.friends.add(b);
      b.friends.add(a);
    }
    this.groups = [...new Set(this.stars.map((s) => s.group))].sort().map((id) => ({ id }));
    const fresh = this.stars.filter((s) => !places.has(s.id));
    const reach = 90 + 26 * Math.cbrt(this.stars.length) * 2;
    if (this.project) this.groups.forEach((g, i) => { g.at = spread(i, this.groups.length, reach * 0.75); });
    else {
      // One galaxy per project, and its folders around the centre of that.
      const projects = [...new Set(this.stars.map((s) => s.node.project))].sort();
      for (const g of this.groups) {
        const own = this.groups.filter((x) => x.id.split("/")[0] === g.id.split("/")[0]);
        const i = projects.indexOf(g.id.split("/")[0]), turn = (i / projects.length) * 2 * Math.PI, far = projects.length > 1 ? reach * 1.15 : 0;
        const centre = [Math.cos(turn) * far, (i % 2 ? 0.16 : -0.16) * far, Math.sin(turn) * far], part = spread(own.indexOf(g), own.length, reach * 0.4);
        g.at = centre.map((v, k) => v + part[k]);
      }
    }
    const centres = new Map(this.groups.map((g) => [g.id, g.at]));
    for (const star of this.stars) {
      star.home = centres.get(star.group);
      star.r = 2.6 + Math.min(5, Math.sqrt(star.node.words) / 5) + Math.min(5, star.degree * 0.9);
      if (!places.has(star.id)) {
        const r = random(star.id);
        places.set(star.id, { x: star.home[0] + (r() - 0.5) * 90, y: star.home[1] + (r() - 0.5) * 90, z: star.home[2] + (r() - 0.5) * 90, vx: 0, vy: 0, vz: 0 });
      }
      star.p = places.get(star.id);
    }
    if (fresh.length) {
      this.heat = 1;
      // Mostly settled before the first picture, the rest is a pleasure to watch.
      const until = performance.now() + 80;
      while (this.heat > 0.06 && performance.now() < until) this.settle();
    }
    this.measure(1);
    this.touch();
  }

  /// Where the middle is and how much room everything needs, so that it fits.
  measure(share) {
    if (!this.stars.length) return;
    const towards = (old, now) => old + (now - old) * share;
    this.mid = ["x", "y", "z"].map((k, i) => {
      const all = this.stars.map((s) => s.p[k]);
      return towards(this.mid[i], (Math.min(...all) + Math.max(...all)) / 2);
    });
    const [x, y, z] = this.mid;
    this.wide = towards(this.wide, Math.max(60, ...this.stars.map((s) => Math.hypot(s.p.x - x, s.p.z - z))) + 14);
    this.high = towards(this.high, Math.max(40, ...this.stars.map((s) => Math.abs(s.p.y - y))) + 14);
  }

  /// One step of the forces: links pull, notes keep their distance.
  settle() {
    const { stars, lines } = this, n = stars.length, few = n <= 420;
    for (let i = 0; i < n; i++) {
      const a = stars[i].p;
      const tries = few ? n - i - 1 : 160;
      for (let k = 1; k <= tries; k++) {
        const b = stars[few ? i + k : Math.floor(Math.random() * n)].p;
        if (a === b) continue;
        const dx = a.x - b.x, dy = a.y - b.y, dz = a.z - b.z, d = dx * dx + dy * dy + dz * dz + 30;
        if (d > 32000) continue;
        const f = ((few ? 900 : (900 * n) / 320) / d / Math.sqrt(d)) * 4;
        a.vx += dx * f; a.vy += dy * f; a.vz += dz * f;
        b.vx -= dx * f; b.vy -= dy * f; b.vz -= dz * f;
      }
    }
    for (const { a: { p: a }, b: { p: b }, near } of lines) {
      const dx = b.x - a.x, dy = b.y - a.y, dz = b.z - a.z, d = Math.hypot(dx, dy, dz) + 0.01;
      const f = ((d - (near ? 62 : 46)) / d) * (near ? 0.006 : 0.03);
      a.vx += dx * f; a.vy += dy * f; a.vz += dz * f;
      b.vx -= dx * f; b.vy -= dy * f; b.vz -= dz * f;
    }
    const pace = Math.min(1, this.heat + 0.15);
    for (const { p, home } of stars) {
      p.vx += (home[0] - p.x) * 0.012; p.vy += (home[1] - p.y) * 0.012; p.vz += (home[2] - p.z) * 0.012;
      const v = Math.hypot(p.vx, p.vy, p.vz), limit = v > 12 ? 12 / v : 1;
      p.x += p.vx * limit * pace; p.y += p.vy * limit * pace; p.z += p.vz * limit * pace;
      p.vx *= 0.8; p.vy *= 0.8; p.vz *= 0.8;
    }
    this.heat = this.heat > 0.01 ? this.heat * 0.985 : 0;
    this.measure(0.2);
  }

  /// Somebody has just changed this note.
  wave(id, by) {
    const star = this.stars.find((s) => s.id === id);
    if (star) this.waves.push({ star, by, from: performance.now() });
    this.touch();
  }

  /// Flies to a note and leaves it in the middle.
  visit(star) {
    this.chosen = star;
    this.free ||= Boolean(star);
    if (star) this.goal = { x: star.p.x - this.mid[0], y: star.p.y - this.mid[1], z: star.p.z - this.mid[2], zoom: Math.max(this.view.zoom, 1.9) };
    this.touch();
  }

  reset() {
    this.chosen = null;
    this.free = false;
    this.goal = { x: 0, y: 0, z: 0, zoom: 1 };
    this.touch();
  }

  // --- pointer ---------------------------------------------------------------------

  listen() {
    const { canvas } = this, fingers = new Map();
    let moved = 0, last = null, pinch = 0;
    const spot = (e) => { const r = canvas.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
    canvas.addEventListener("pointermove", (e) => {
      const at = spot(e);
      if (fingers.has(e.pointerId)) {
        const before = fingers.get(e.pointerId);
        fingers.set(e.pointerId, at);
        if (fingers.size === 2) {
          const [a, b] = [...fingers.values()], now = Math.hypot(a[0] - b[0], a[1] - b[1]);
          if (pinch) this.zoom(now / pinch);
          pinch = now;
          return;
        }
        const dx = at[0] - before[0], dy = at[1] - before[1];
        moved += Math.abs(dx) + Math.abs(dy);
        if (e.buttons & 6 || e.shiftKey) this.slide(dx, dy);
        else {
          this.spin = { yaw: dx * 0.006, pitch: dy * 0.006 };
          this.turn(this.spin);
        }
      } else this.point(at);
      this.touch();
    });
    canvas.addEventListener("pointerdown", (e) => {
      if (this.still) return;
      canvas.setPointerCapture(e.pointerId);
      fingers.set(e.pointerId, spot(e));
      moved = 0;
      pinch = 0;
      this.goal = null;
      this.spin = { yaw: 0, pitch: 0 };
      last = spot(e);
    });
    const up = (e) => {
      if (fingers.delete(e.pointerId) && moved < 5 && last) {
        this.point(last);
        this.pick(this.hot ?? null);
      }
      last = null;
    };
    canvas.addEventListener("pointerup", up);
    canvas.addEventListener("pointercancel", (e) => fingers.delete(e.pointerId));
    canvas.addEventListener("pointerleave", () => { if (!fingers.size) { this.hot = null; this.hover(null); this.touch(); } });
    canvas.addEventListener("contextmenu", (e) => { if (!this.still) e.preventDefault(); });
    canvas.addEventListener("wheel", (e) => {
      if (this.still) return;
      e.preventDefault();
      this.goal = null;
      this.zoom(Math.exp(-e.deltaY * (e.deltaMode ? 0.05 : 0.0014)));
    }, { passive: false });
  }

  turn({ yaw, pitch }) {
    this.view.yaw += yaw;
    this.view.pitch = Math.max(-1.45, Math.min(1.45, this.view.pitch + pitch));
  }

  zoom(by) {
    this.free = true;
    this.view.zoom = Math.max(0.35, Math.min(7, this.view.zoom * by));
    this.touch();
  }

  slide(dx, dy) {
    this.free = true;
    const { yaw, pitch } = this.view, s = 1 / (this.scale * this.view.zoom);
    const x = -dx * s, y = -dy * s;
    this.view.x += x * Math.cos(yaw) + y * Math.sin(pitch) * Math.sin(yaw);
    this.view.y += y * Math.cos(pitch);
    this.view.z += -x * Math.sin(yaw) + y * Math.sin(pitch) * Math.cos(yaw);
  }

  point([x, y]) {
    let best = null, least = Infinity;
    for (const s of this.stars) {
      if (!s.at || s.alpha < 0.3) continue;
      const d = Math.hypot(s.at[0] - x, s.at[1] - y) - s.at[2];
      if (d < 9 && d + s.at[3] * 0.01 < least) { least = d + s.at[3] * 0.01; best = s; }
    }
    if (best === this.hot) return;
    this.hot = best;
    this.canvas.style.cursor = this.still ? "pointer" : best ? "pointer" : "grab";
    this.hover(best);
  }

  // --- drawing ------------------------------------------------------------------------

  touch() {
    this.touched = performance.now();
    this.wake();
  }

  /// `lazy`: 25 pictures a second are plenty while it only turns by itself.
  wake(lazy) {
    if (!this.visible || this.awake === "soon" || (lazy && this.awake)) return;
    clearTimeout(this.nap);
    this.awake = lazy ? "later" : "soon";
    const next = () => { this.awake = "soon"; requestAnimationFrame((t) => this.frame(t)); };
    if (lazy) this.nap = setTimeout(next, 30);
    else next();
  }

  resize() {
    const { clientWidth: w, clientHeight: hh } = this.canvas;
    if (!w || !hh) return;
    // Sharp on fine screens, but never more than the processor draws with ease.
    const dense = Math.min(devicePixelRatio || 1, 2, Math.max(0.75, Math.sqrt(2.8e6 / (w * hh))));
    [this.w, this.h] = [w, hh];
    this.canvas.width = w * dense;
    this.canvas.height = hh * dense;
    this.pen.setTransform(dense, 0, 0, dense, 0, 0);
    this.draw(performance.now());
    this.wake();
  }

  frame(now) {
    this.awake = null;
    if (!this.visible || document.hidden) {
      if (document.hidden) document.addEventListener("visibilitychange", () => this.wake(), { once: true });
      return;
    }
    // A monitor with 144 pictures a second would only cost more.
    if (now - (this.last ?? 0) < 14) return this.wake();
    const passed = Math.min(80, now - (this.last ?? now));
    this.last = now;
    if (this.heat) this.settle();
    if (this.goal) {
      let far = 0;
      for (const [k, v] of Object.entries(this.goal)) {
        const d = v - this.view[k];
        this.view[k] += d * Math.min(1, passed * 0.007);
        far = Math.max(far, Math.abs(d) / (k === "zoom" ? 1 : 100));
      }
      if (far < 0.004) this.goal = null;
    }
    this.turn(this.spin);
    this.spin.yaw *= 0.94;
    this.spin.pitch *= 0.94;
    // It slows down gently, and sooner if somebody works in another window.
    const left = (document.hasFocus() ? REST : REST / 4) - (now - this.touched), resting = calmMotion.matches || left <= 0;
    if (!resting && !this.hot && !this.chosen && Math.abs(this.spin.yaw) < 0.002) this.view.yaw += passed * Math.min(1, left / 2500) * (this.still ? 0.00009 : 0.00005);
    const moving = this.draw(now), busy = moving || this.heat || this.goal || this.waves.length || Math.abs(this.spin.yaw) + Math.abs(this.spin.pitch) > 0.0005 || now - this.touched < 300;
    if (busy || !resting) this.wake(!busy);
  }

  colourOf(star) {
    if (this.colour === "person") return toneColor(who(star.node.by).user);
    if (this.colour === "age") {
      const days = (Date.now() - star.node.updated) / 864e5;
      return days < 1 ? "#ffb14a" : days < 7 ? "#f2856d" : days < 30 ? "#a97bd6" : "#6d7fa8";
    }
    return this.project ? FOLDERS[this.groups.findIndex((g) => g.id === star.folder) % FOLDERS.length] ?? FOLDERS[0] : toneColor(star.node.project);
  }

  /// A soft ball, drawn once per colour and then only copied.
  glow(colour) {
    if (this.glows.has(colour)) return this.glows.get(colour);
    const c = document.createElement("canvas");
    c.width = c.height = 128;
    const pen = c.getContext("2d"), dark = this.dark;
    const halo = pen.createRadialGradient(64, 64, 14, 64, 64, 64);
    for (let t = 0; t <= 1; t += 0.1) {
      const alpha = Math.round((dark ? 105 : 58) * (1 - t) ** 2.4);
      halo.addColorStop(t, colour + alpha.toString(16).padStart(2, "0"));
    }
    pen.fillStyle = halo;
    pen.fillRect(0, 0, 128, 128);
    const ball = pen.createRadialGradient(57, 56, 1, 64, 64, 17);
    ball.addColorStop(0, dark ? "#ffffff" : mix(colour, "#ffffff", 0.45));
    ball.addColorStop(0.35, dark ? mix(colour, "#ffffff", 0.22) : colour);
    ball.addColorStop(1, dark ? colour : mix(colour, "#000000", 0.18));
    pen.fillStyle = ball;
    pen.beginPath();
    pen.arc(64, 64, 16, 0, 7);
    pen.fill();
    this.glows.set(colour, c);
    return c;
  }

  draw(now) {
    const { pen, w, h: hh, view } = this;
    if (!w) return false;
    if (!this.ink) {
      const css = getComputedStyle(this.canvas);
      this.ink = css.color;
      this.font = css.fontFamily;
      this.dark = css.getPropertyValue("--dark").trim() === "1";
    }
    pen.clearRect(0, 0, w, hh);
    // Far enough away to stay outside, however large it is.
    const depth = Math.max(760, 2.7 * Math.max(this.wide, this.high)), sy = Math.sin(view.yaw), cy = Math.cos(view.yaw), sp = Math.sin(view.pitch), cp = Math.cos(view.pitch);
    // Names need some air at the edges.
    const room = [w * (this.still && !this.project ? 0.52 : 0.84), hh - (this.still ? 64 : 190)];
    this.scale = Math.min(room[0] / 2 / this.wide, room[1] / 2 / (this.high + this.wide * 0.25)) * this.fit.s;
    const aside = this.shift ?? 0.5;
    this.aside = this.aside == null || this.still ? aside : this.aside + (aside - this.aside) * 0.12;
    if (this.chosen) { this.fit.x *= 0.9; this.fit.y *= 0.9; }
    const s = this.scale * view.zoom, middle = [w * this.aside + this.fit.x, hh / 2 + this.fit.y];
    let moving = false;
    const focus = this.hot ?? this.chosen, query = this.query.trim().toLowerCase();
    // Many stars are smaller stars, and zooming in makes them larger again.
    const crowd = Math.max(0.24, Math.min(1, Math.sqrt((w * hh) / this.stars.length) / 75)), grow = Math.min(2.2, 0.55 + s * 0.62) * Math.min(1, crowd * Math.max(1, view.zoom ** 0.8));
    const place = (x, y, z) => {
      x -= view.x + this.mid[0]; y -= view.y + this.mid[1]; z -= view.z + this.mid[2];
      const a = x * cy - z * sy, b = x * sy + z * cy, c = y * cp - b * sp, d = y * sp + b * cp;
      const k = depth / Math.max(depth / 9, depth + d * view.zoom ** 0.6);
      return [middle[0] + a * s * k, middle[1] + c * s * k, k, d];
    };
    for (const star of this.stars) {
      const wanted = star.node.created > this.until ? 0
        : query ? (`${star.node.title} ${star.node.path}`.toLowerCase().includes(query) ? 1 : 0.1)
          : focus && !this.still ? (star === focus || focus.friends.has(star) ? 1 : 0.16) : 1;
      if (Math.abs(star.alpha - wanted) > 0.01) {
        star.alpha += (wanted - star.alpha) * 0.16;
        moving = true;
      } else star.alpha = wanted;
      const [x, y, k, d] = place(star.p.x, star.p.y, star.p.z);
      star.at = [x, y, star.r * k * grow, d, k];
    }
    if (!this.free && !this.goal && this.stars.length) {
      const [xs, ys] = [0, 1].map((i) => this.stars.map((star) => star.at[i]));
      const [left, right, top, bottom] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
      const f = this.fit, pace = this.drawn ? 0.05 : 1, more = Math.min(room[0] / (right - left + 1), room[1] / (bottom - top + 1));
      f.s = Math.max(0.5, Math.min(3, f.s * (1 + (more - 1) * pace)));
      f.x += (w * (this.shift ?? 0.5) - (left + right) / 2) * pace;
      f.y += (hh / 2 + 6 - (top + bottom) / 2) * pace;
      // The first picture is already right.
      if (!this.drawn) { this.drawn = true; return this.draw(now); }
    }
    // Lines first, in three depths, so that far ones are fainter.
    for (const real of [false, true]) {
      if (!real && !this.near) continue;
      for (const line of this.lines) {
        if (Boolean(line.near) === real) continue;
        const { a, b } = line, both = Math.min(a.alpha, b.alpha);
        if (both < 0.03) continue;
        const bright = focus && (a === focus || b === focus) ? 2.4 : 1;
        pen.globalAlpha = Math.min(0.9, both * bright * (real ? 0.3 : 0.11) * Math.max(0.3, (a.at[4] + b.at[4]) / 2 - 0.25));
        pen.strokeStyle = this.ink;
        pen.lineWidth = real ? 1.1 : 0.8;
        pen.setLineDash(real ? [] : [2, 5]);
        pen.beginPath();
        pen.moveTo(a.at[0], a.at[1]);
        pen.lineTo(b.at[0], b.at[1]);
        pen.stroke();
      }
    }
    pen.setLineDash([]);
    const order = this.stars.filter((x) => x.alpha > 0.02).sort((a, b) => b.at[3] - a.at[3]);
    for (const star of order) {
      const [x, y, r, , k] = star.at;
      pen.globalAlpha = star.alpha * Math.max(0.35, Math.min(1, k * k * 1.05));
      const size = (star === focus ? r * 1.35 : r) * 8;
      pen.drawImage(this.glow(this.colourOf(star)), x - size / 2, y - size / 2, size, size);
    }
    this.waves = this.waves.filter((v) => now - v.from < 5000);
    for (const { star, by, from } of this.waves) {
      const [x, y, r] = star.at, t = (now - from) / 5000;
      pen.strokeStyle = toneColor(who(by).user);
      pen.lineWidth = 2;
      for (const shift of [0, 0.14, 0.28]) {
        const u = Math.max(0, Math.min(1, t * 1.6 - shift));
        if (!u || u === 1) continue;
        pen.globalAlpha = (1 - u) * 0.8;
        pen.beginPath();
        pen.arc(x, y, r + u * 46, 0, 7);
        pen.stroke();
      }
      pen.globalAlpha = t < 0.85 ? 1 : (1 - t) / 0.15;
      this.write(`${who(by).name} · ${noteName(star.node.path)}`, x, y - r - 14, 600, 12.5);
    }
    this.label(order, focus, query, place);
    pen.globalAlpha = 1;
    return moving;
  }

  write(text, x, y, weight, size) {
    const { pen } = this;
    pen.font = `${weight} ${size}px ${this.font}`;
    pen.textAlign = "center";
    pen.lineJoin = "round";
    pen.lineWidth = 4;
    pen.strokeStyle = this.dark ? "#101113cc" : "#ffffffdd";
    pen.strokeText(text, x, y);
    pen.fillStyle = this.ink;
    pen.fillText(text, x, y);
  }

  /// Names where there is room, important ones first.
  label(order, focus, query, place) {
    const { pen } = this, taken = [];
    const free = (x, y, width, height) => {
      const box = [x - width / 2 - 4, y - height, x + width / 2 + 4, y + 4];
      if (taken.some((t) => box[0] < t[2] && box[2] > t[0] && box[1] < t[3] && box[3] > t[1])) return false;
      taken.push(box);
      return true;
    };
    if (!this.still || !this.project) {
      for (const group of this.groups ?? []) {
        const id = this.project ? group.id : group.id.split("/")[0];
        if (!id || group.done === order || (!this.project && this.groups.find((g) => g.id.split("/")[0] === id) !== group)) continue;
        const own = order.filter((s) => (this.project ? s.group === group.id : s.node.project === id) && s.alpha > 0.4);
        if (own.length < (this.project ? 2 : 1)) continue;
        const top = Math.min(...own.map((s) => s.at[1] - s.at[2])), x = own.reduce((n, s) => n + s.at[0], 0) / own.length;
        pen.font = `650 ${this.still ? 13 : 14}px ${this.font}`;
        const text = this.project ? id : state.projects.find((p) => p.id === id)?.name ?? id, width = pen.measureText(text).width;
        if (top < 16 || !free(x, top - 12, width, 14)) continue;
        pen.globalAlpha = focus && !this.still ? 0.25 : 0.62;
        this.write(text, x, top - 12, 650, this.still ? 13 : 14);
      }
    }
    if (this.still) return;
    const rank = (s) => (s === focus ? 1e6 : focus?.friends.has(s) ? 1e5 : 0) + s.at[2] * 10 + s.at[4] * 30;
    const most = query || focus ? 60 : Math.min(46, 8 + 12 * this.view.zoom ** 2);
    for (const star of [...order].sort((a, b) => rank(b) - rank(a)).slice(0, most)) {
      if (star.alpha < 0.5) continue;
      const [x, y, r, , k] = star.at, text = star.node.title.length > 34 ? `${star.node.title.slice(0, 32)}…` : star.node.title;
      const size = star === focus ? 13.5 : 12;
      pen.font = `${star === focus ? 650 : 500} ${size}px ${this.font}`;
      if (!free(x, y + r + 15, pen.measureText(text).width, size)) continue;
      pen.globalAlpha = star.alpha * (star === focus ? 1 : Math.max(0.3, Math.min(0.85, k * 0.8)));
      this.write(text, x, y + r + 15, star === focus ? 650 : 500, size);
    }
  }
}

const previews = new Map();

/// The small turning sky on other pages. A click opens the big one.
export function skyPreview(project, shift) {
  const key = `sky-${project ?? "all"}`;
  // It is on the page already and looks after itself.
  if (previews.get(key)?.isConnected) return h("div", { key, keep: true });
  const canvas = h("canvas", { class: "sky", role: "img", "aria-label": "Karte der Notizen in 3D", onclick: () => goto(project ? `#/p/${project}/karte` : "#/karte") });
  const box = h("div", { class: "sky-box", key, keep: true }, canvas);
  const sky = new Sky(canvas, { project, still: true });
  sky.shift = shift;
  sky.feed(state.graph);
  previews.set(key, box);
  const stop = watch((event) => {
    if (!box.isConnected && sky.mounted) {
      stop();
      sky.end();
    } else if (event.what === "graph") sky.feed(state.graph);
    else if (event.event === "note_changed") sky.wave(`${event.project}/${event.path}`, event.by);
    sky.mounted ||= box.isConnected;
  });
  return box;
}

// --- the page ----------------------------------------------------------------------------

export function mapView({ project }) {
  const p = project ? state.projects.find((x) => x.id === project) : null;
  let chosen = null, text = null, playing = null, position = 1, settings = { near: true, colour: "folder" }, paint = () => {};
  const canvas = h("canvas", { class: "sky", tabindex: 0, "aria-label": "Karte der Notizen in 3D. Liste der Notizen unter „Notizen“." });
  const stage = h("div", { class: "stage", key: "stage", keep: true }, canvas);
  const sky = new Sky(canvas, { project, pick: choose });
  sky.feed(state.graph);

  function choose(star) {
    chosen = star?.node ?? null;
    text = null;
    // The open note covers the right side.
    sky.shift = star && sky.w > 860 ? (sky.w - 376) / 2 / sky.w : 0.5;
    sky.visit(star);
    paint();
    if (chosen) {
      const now = chosen;
      readNote(chosen.project, chosen.path).then((note) => { if (chosen === now) { text = note.content; paint(); } }, () => {});
    }
  }
  const nodes = () => state.graph.nodes.filter((n) => !project || n.project === project);
  const span = () => {
    const from = Math.min(...nodes().map((n) => n.created), Date.now() - 36e5);
    return [from, Date.now()];
  };
  function seek(value) {
    position = value;
    const [from, to] = span();
    sky.until = value >= 1 ? Infinity : from + (to - from) * value;
    sky.touch();
    paint();
  }
  /// Shows how the knowledge has grown.
  function play() {
    if (playing) return stopPlaying();
    let at = position >= 1 ? 0 : position, last = performance.now();
    const step = (now) => {
      at = Math.min(1, at + (now - last) / 9000);
      last = now;
      seek(at);
      if (at < 1) playing = requestAnimationFrame(step);
      else stopPlaying();
    };
    playing = requestAnimationFrame(step);
    paint();
  }
  function stopPlaying() {
    cancelAnimationFrame(playing);
    playing = null;
    paint();
  }
  const set = (change) => {
    settings = { ...settings, ...change };
    Object.assign(sky, settings);
    sky.touch();
    paint();
  };

  function panel() {
    if (!chosen) return "";
    const around = neighbours(chosen.project, chosen.path);
    const row = (n) => h("button", { type: "button", class: "line", onclick: () => choose(sky.stars.find((s) => s.node.path === n.path && s.node.project === n.project)) },
      h("i", { class: "dot", style: { background: sky.colourOf({ node: n, folder: folderOf(n) }) } }), h("span", { class: "grow" }, n.title));
    return h("aside", { class: "panel", key: "panel" },
      h("header", {}, h("div", { class: "grow" }, h("h2", {}, chosen.title), h("p", { class: "weak" }, chosen.path)), button("", () => choose(null), { icon: "x", title: "Schließen", kind: "quiet" })),
      h("div", { class: "byline" }, avatar(chosen.by, 24), name(chosen.by), h("span", { class: "weak" }, ago(chosen.updated))),
      h("div", { class: "panel-text" }, text == null ? h("p", { class: "weak" }, "Lädt …") : markdown(text, links(chosen.project, chosen.path))),
      around.links.length ? [h("h4", {}, "Verknüpft"), around.links.map(row)] : "",
      around.near.length ? [h("h4", {}, "Ähnlich"), around.near.map(row)] : "",
      h("footer", {}, button("Notiz öffnen", () => goto(address(chosen.project, chosen.path)), { icon: "notes", kind: "primary" })));
  }

  return {
    title: p ? `Karte · ${p.name}` : "Karte",
    full: true,
    paints: (run) => { paint = run; },
    hear(event) {
      if (event.what === "graph") sky.feed(state.graph);
      if (event.event === "note_changed") sky.wave(`${event.project}/${event.path}`, event.by);
    },
    leave() {
      cancelAnimationFrame(playing);
      sky.end();
    },
    render() {
      const all = nodes(), there = (at) => { const n = state.graph.nodes[at]; return n.created <= sky.until && (!project || n.project === project); };
      const real = state.graph.links.filter((l) => !l.near && there(l.a) && there(l.b)).length;
      if (!all.length) {
        return h("div", { class: "centre" }, empty("map", "Noch keine Sterne", "Sobald Agents Notizen schreiben, entsteht hier eine Karte des Wissens, mit allen Verknüpfungen."));
      }
      const [from] = span(), now = position >= 1 ? Date.now() : sky.until;
      const shown = all.filter((n) => n.created <= sky.until).length;
      // Moving the canvas out of the page and back would interrupt a drag.
      return [stage.isConnected ? h("div", { key: "stage", keep: true }) : stage,
        h("div", { class: "map-top" },
          h("label", { class: "search" }, icon("search", 16), h("input", { type: "search", placeholder: "In der Karte suchen", "aria-label": "In der Karte suchen", oninput: (e) => { sky.query = e.target.value; sky.touch(); } })),
          segmented({ folder: project ? "Ordner" : "Projekt", person: "Person", age: "Alter" }, settings.colour, (colour) => set({ colour }), "Farben nach"),
          h("label", { class: "switch" }, h("input", { type: "checkbox", checked: settings.near, onchange: (e) => set({ near: e.target.checked }) }), h("i"), "Ähnliche verbinden")),
        settings.colour === "age" ? h("div", { class: "map-key" }, [["#ffb14a", "heute"], ["#f2856d", "diese Woche"], ["#a97bd6", "dieser Monat"], ["#6d7fa8", "älter"]].map(([c, t]) => h("span", {}, h("i", { class: "dot", style: { background: c } }), t))) : "",
        h("div", { class: "map-time" },
          button("", play, { icon: playing ? "pause" : "play", title: playing ? "Anhalten" : "Wachstum abspielen", kind: "round" }),
          h("input", { type: "range", min: 0, max: 1000, value: Math.round(position * 1000), "aria-label": "Zeitpunkt", oninput: (e) => { if (playing) stopPlaying(); seek(e.target.value / 1000); }, style: { "--at": `${position * 100}%` } }),
          h("span", { class: "map-date" }, position >= 1 ? "heute" : new Date(now).toLocaleDateString("de", { day: "numeric", month: "short", ...(now - from < 3 * 864e5 && { hour: "2-digit", minute: "2-digit" }) })),
          h("span", { class: "weak" }, `${plural(shown, "Notiz", "Notizen")}, ${plural(real, "Verknüpfung", "Verknüpfungen")}`),
          button("", () => { choose(null); sky.reset(); }, { icon: "focus", title: "Alles zeigen", kind: "quiet" })),
        panel()];
    },
  };
}

// --- a project's sign -----------------------------------------------------------------------

/// A flat picture of the notes of a project, for its card. No two look alike.
export function emblem(id) {
  const nodes = state.graph.nodes.map((n, i) => ({ n, i })).filter(({ n }) => n.project === id).slice(0, 60);
  const folders = [...new Set(nodes.map(({ n }) => folderOf(n)))].sort(), W = 320, H = 110;
  const at = new Map();
  nodes.forEach(({ n, i }) => {
    const r = random(`${n.project}/${n.path}`), f = folders.indexOf(folderOf(n));
    const cx = W * ((f + 0.5) / folders.length);
    at.set(i, [Math.max(10, Math.min(W - 10, cx + (r() - 0.5) * (W / folders.length) * 0.95)), 14 + r() * (H - 28), 1.5 + Math.min(3, Math.sqrt(n.words) / 9)]);
  });
  const lines = state.graph.links.filter((l) => at.has(l.a) && at.has(l.b));
  const path = (list) => list.map((l) => `M${at.get(l.a)[0].toFixed(1)} ${at.get(l.a)[1].toFixed(1)}L${at.get(l.b)[0].toFixed(1)} ${at.get(l.b)[1].toFixed(1)}`).join("");
  const stars = [...at.values()].map(([x, y, r]) => `M${(x - r).toFixed(1)} ${y.toFixed(1)}a${r.toFixed(1)} ${r.toFixed(1)} 0 1 0 ${(2 * r).toFixed(1)} 0a${r.toFixed(1)} ${r.toFixed(1)} 0 1 0 ${(-2 * r).toFixed(1)} 0`).join("");
  return h("div", { class: "emblem", style: tone(id) }, h("svg", { viewBox: `0 0 ${W} ${H}`, preserveAspectRatio: "xMidYMid slice", "aria-hidden": "true" },
    h("path", { class: "faint", d: path(lines.filter((l) => l.near)) }), h("path", { class: "line", d: path(lines.filter((l) => !l.near)) }), h("path", { class: "stars", d: stars })));
}
