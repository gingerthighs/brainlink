// The small foundation: building and updating elements, names, times, Markdown.
//
// Everything that people or agents have written is inserted as text, never as
// HTML.

/// Builds an element. `on…` is a listener, `key` marks the same element across
/// updates, and `keep` leaves everything inside it alone.
export function h(tag, props, ...children) {
  const svg = tag === "svg" || tag === "path";
  const element = svg ? document.createElementNS("http://www.w3.org/2000/svg", tag) : document.createElement(tag);
  for (const [name, value] of Object.entries(props ?? {})) {
    if (value == null || value === false) continue;
    if (name.startsWith("on")) listen(element, name.slice(2), value);
    else if (name === "key") element.key = value;
    else if (name === "keep") element.keep = true;
    else if (name === "value" || name === "checked" || name === "indeterminate") element[name] = value;
    else if (name === "style") for (const [k, v] of Object.entries(value)) element.style.setProperty(k, v);
    else element.setAttribute(name, value === true ? "" : value);
  }
  element.append(...flat(children));
  return element;
}

const flat = (list) => list.flat(Infinity).filter((c) => c != null && c !== false && c !== "")
  .map((c) => (c instanceof Node ? c : document.createTextNode(c)));

/// Listeners live in a table, so an update can replace them.
function listen(element, type, run) {
  element.runs ??= {};
  if (!element.runs[type]) element.addEventListener(type, call);
  element.runs[type] = run;
}
function call(event) {
  return this.runs?.[event.type]?.(event);
}

/// Makes the content of `box` look like `children`, and touches only what
/// differs. Focus, scroll position and running animations survive.
export function render(box, ...children) {
  const wanted = flat(children), keyed = new Map(), keys = new Set(wanted.map((w) => w.key));
  for (const child of box.childNodes) if (child.key != null) keyed.set(child.key, child);
  let at = box.firstChild;
  for (const want of wanted) {
    let have = want.key != null ? keyed.get(want.key) : at;
    if (!have || have.nodeName !== want.nodeName || (want.key == null && have.key != null)) {
      box.insertBefore(want, at);
      continue;
    }
    // What nobody wants any more goes first: moving an element would take the
    // focus away from it.
    while (at && at !== have && want.key != null && have && (at.key == null || !keys.has(at.key))) {
      const gone = at;
      at = at.nextSibling;
      gone.remove();
    }
    if (have === at) at = at.nextSibling;
    else box.insertBefore(have, at);
    update(have, want);
  }
  while (at) {
    const next = at.nextSibling;
    at.remove();
    at = next;
  }
}

function update(have, want) {
  if (have === want) return;
  if (have.nodeType === Node.TEXT_NODE) {
    if (have.data !== want.data) have.data = want.data;
    return;
  }
  if (have.keep && want.keep) return;
  for (const { name } of [...have.attributes]) {
    if (name !== "style" && !want.hasAttribute(name) && !(name === "open" && have.nodeName === "DIALOG")) have.removeAttribute(name);
  }
  for (const { name, value } of want.attributes) {
    if (name !== "style" && have.getAttribute(name) !== value) have.setAttribute(name, value);
  }
  if (have.style.cssText !== want.style.cssText) have.style.cssText = want.style.cssText;
  for (const type of Object.keys(have.runs ?? {})) if (!want.runs?.[type]) have.runs[type] = null;
  for (const [type, run] of Object.entries(want.runs ?? {})) listen(have, type, run);
  render(have, ...want.childNodes);
  // What somebody is typing right now wins over an older value.
  if ("value" in have && have !== document.activeElement && ["INPUT", "TEXTAREA", "SELECT"].includes(have.nodeName)) {
    if (have.type === "checkbox") have.checked = want.checked;
    else if (have.value !== want.value && (want.value || have.nodeName === "SELECT")) have.value = want.value;
  }
}

// --- names -------------------------------------------------------------------

const TONES = [
  ["#ff8f6b", "#e14d7e"], ["#6a9bff", "#7560ee"], ["#3cc79a", "#1f92b5"], ["#f5bb4b", "#ea7440"], ["#cf7df2", "#8260f2"],
  ["#47bfe6", "#4676f0"], ["#9ccb55", "#2fa071"], ["#f77f9c", "#b764e6"], ["#dfac74", "#b06a50"], ["#5ccfcb", "#4f86e4"],
];

function hash(text) {
  let n = 2166136261;
  for (const c of text) n = Math.imul(n ^ c.codePointAt(0), 16777619) >>> 0;
  return n;
}

const slot = (name) => hash(`${name}·`) % TONES.length;
const TAKEN = "brainlink-tones";
const given = JSON.parse(localStorage.getItem(TAKEN) ?? "{}");

/// Keeps two people, or two projects, from looking alike. Whoever came first
/// keeps the colour.
export function spreadTones(names) {
  const taken = new Set(names.map((name) => given[name]));
  for (const name of names.filter((n) => given[n] == null)) {
    let at = slot(name);
    for (let i = 0; i < TONES.length && taken.has(at); i++) at = (at + 3) % TONES.length;
    taken.add(given[name] = at);
  }
  localStorage.setItem(TAKEN, JSON.stringify(given));
}

/// A person or project keeps the same two colours everywhere.
export function tone(name) {
  const [a, b] = TONES[given[name] ?? slot(name)];
  return { "--a": a, "--b": b };
}
export const toneColor = (name) => tone(name)["--a"];

export const capital = (text) => text.charAt(0).toUpperCase() + text.slice(1);

const KINDS = { claude: "Claude", codex: "Codex", opencode: "OpenCode" };

/// Agents by handle and by address. Sessions that ended are in here too,
/// because their messages, notes and tasks are still around.
const met = new Map();
export function introduce(agents) {
  for (const a of agents) {
    met.set(a.handle, a);
    // Two sessions may have had the same name, one after the other.
    if (a.address && (a.state !== "gone" || !met.has(a.address))) met.set(a.address, a);
  }
}

/// What a person wants to read about `anna/claude-2` or `anna/login-rework`:
/// agents are called like their session.
export function who(handle) {
  const [user, agent] = (handle || "?").split("/"), person = capital(user);
  if (handle === "brainlink") return { user, person, name: "BrainLink", handle, address: handle };
  if (!agent) return { user, person, name: person, handle, address: handle };
  const a = met.get(handle), kind = a?.kind ?? agent.replace(/-\d+$/, ""), program = KINDS[kind] ?? capital(kind);
  return { user, person, kind, program, name: a?.name || (a && a.state !== "gone" ? `${program}, neue Sitzung` : program), handle, address: a?.address || handle };
}

/// What an agent is up to, in one word and in a sentence.
export function mood(a) {
  if (a.state === "gone") return ["nicht da", "Diese Sitzung ist geschlossen."];
  if (a.state === "working") return ["arbeitet", "Liest Nachrichten zwischendurch."];
  return a.deaf ? ["schläft", "Lässt sich gerade nicht wecken. Liest Nachrichten erst bei der nächsten Eingabe in der Sitzung."] : ["bereit", "Eine Nachricht weckt ihn."];
}

export const plural = (n, one, many) => `${n.toLocaleString("de")} ${n === 1 ? one : many}`;

export const slug = (text) => text.trim().toLowerCase().replace(/ä/g, "ae").replace(/ö/g, "oe").replace(/ü/g, "ue").replace(/ß/g, "ss")
  .normalize("NFD").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40);

export const noteName = (path) => path.split("/").pop().replace(/\.md$/i, "");

// --- times -------------------------------------------------------------------

const clock = new Intl.DateTimeFormat("de", { hour: "2-digit", minute: "2-digit" });
const short = new Intl.DateTimeFormat("de", { day: "numeric", month: "short" });
const long = new Intl.DateTimeFormat("de", { weekday: "long", day: "numeric", month: "long" });
const full = new Intl.DateTimeFormat("de", { dateStyle: "full", timeStyle: "short" });

const midnight = (ms) => new Date(ms).setHours(0, 0, 0, 0);
export const time = (ms) => clock.format(ms);

export function ago(ms) {
  const minutes = Math.floor((Date.now() - ms) / 60000);
  if (minutes < 1) return "gerade eben";
  if (minutes < 60) return `vor ${minutes} Min.`;
  const days = Math.round((midnight(Date.now()) - midnight(ms)) / 864e5);
  if (days === 0) return `vor ${Math.floor(minutes / 60)} Std.`;
  if (days === 1) return `gestern, ${clock.format(ms)}`;
  return days < 7 ? `vor ${days} Tagen` : short.format(ms);
}

export function day(ms) {
  const days = Math.round((midnight(Date.now()) - midnight(ms)) / 864e5);
  return days === 0 ? "Heute" : days === 1 ? "Gestern" : long.format(ms);
}

/// A time that says more when the pointer rests on it.
export const stamp = (ms, text = ago(ms)) => h("time", { title: full.format(ms) }, text);

// --- Markdown ------------------------------------------------------------------

const INLINE = new RegExp([
  "`([^`\\n]+)`", // 1 code
  "\\*\\*(.+?)\\*\\*", // 2 bold
  "(?<![\\w*])[*_](?![\\s*_])([^*_\\n]+?)[*_](?![\\w*])", // 3 italic
  "~~(.+?)~~", // 4 struck through
  "\\[\\[([^\\]\\n]+)\\]\\]", // 5 wiki link
  "\\[([^\\]\\n]+)\\]\\(((?:[^()\\s]|\\([^()\\s]*\\))+)\\)", // 6, 7 link
  "(https?://(?:[^\\s<>\"'()]|\\([^\\s<>\"'()]*\\))*(?:[^\\s<>\"'.,;:!?()]|\\([^\\s<>\"'()]*\\)))", // 8 address
  "(?<![\\w/@.-])@([a-z0-9-]+(?:/[a-z0-9-]+)?)", // 9 mention
  "(?<![\\w/.-])((?:[\\w.-]+/)*[\\w.-]+\\.md)\\b", // 10 path of a note
  "(?<![\\w&])#(\\d{1,6})\\b", // 11 task
].join("|"), "gu");

/// `links` turns a name into an address: `{ note(name), task(id) }`.
export function inline(text, links = {}) {
  const out = [];
  let end = 0;
  const note = (name, label) => {
    const href = links.note?.(name);
    return href ? h("a", { class: "ref", href }, label) : label;
  };
  for (const m of text.matchAll(INLINE)) {
    out.push(text.slice(end, m.index));
    end = m.index + m[0].length;
    if (m[1]) {
      const href = /\.md$/.test(m[1]) && links.note?.(m[1]);
      out.push(href ? h("a", { class: "ref", href }, m[1]) : h("code", {}, m[1]));
    } else if (m[2]) out.push(h("strong", {}, inline(m[2], links)));
    else if (m[3]) out.push(h("em", {}, inline(m[3], links)));
    else if (m[4]) out.push(h("s", {}, m[4]));
    else if (m[5]) {
      const [name, label] = m[5].split("|");
      out.push(note(name.split("#")[0].trim(), (label ?? name).trim()));
    } else if (m[6]) {
      out.push(/^https?:\/\//.test(m[7]) ? outside(m[7], m[6]) : note(decode(m[7].split("#")[0]), m[6]));
    } else if (m[8]) out.push(outside(m[8], m[8].replace(/^https?:\/\//, "")));
    else if (m[9]) out.push(h("span", { class: "mention", style: tone(m[9].split("/")[0]), title: m[9] }, `@${met.has(m[9]) ? who(m[9]).name : m[9]}`));
    else if (m[10]) out.push(note(m[10], m[10]));
    else if (m[11]) {
      const href = links.task?.(Number(m[11]));
      out.push(href ? h("a", { class: "ref", href }, m[0]) : m[0]);
    }
  }
  out.push(text.slice(end));
  return out;
}

const decode = (text) => { try { return decodeURIComponent(text); } catch { return text; } };
export const outside = (href, label) => h("a", { href, target: "_blank", rel: "noreferrer" }, label);

/// Everyday Markdown: headings, lists, tables, quotes, code.
export function markdown(text, links) {
  const out = h("div", { class: "prose" });
  const lines = text.replace(/^---\n[\s\S]*?\n---\n/, "").split("\n");
  const say = (line) => inline(line, links);
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    let m;
    if (!line.trim()) i++;
    else if ((m = line.match(/^\s*(```+|~~~+)\s*(\S*)/))) {
      const code = [];
      while (++i < lines.length && !lines[i].trimStart().startsWith(m[1])) code.push(lines[i]);
      i++;
      out.append(h("pre", { "data-lang": m[2] || null }, h("code", {}, code.join("\n"))));
    } else if ((m = line.match(/^(#{1,6})\s+(.*?)\s*#*$/))) {
      out.append(h(`h${Math.min(m[1].length, 4)}`, { id: `h-${slug(m[2])}` }, say(m[2])));
      i++;
    } else if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) {
      out.append(h("hr"));
      i++;
    } else if (/^\s*>/.test(line)) {
      const quote = [];
      while (i < lines.length && /^\s*>/.test(lines[i])) quote.push(lines[i++].replace(/^\s*>\s?/, ""));
      const box = markdown(quote.join("\n"), links);
      out.append(h("blockquote", {}, ...box.childNodes));
    } else if (line.includes("|") && /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(lines[i + 1] ?? "")) {
      const cells = (row) => row.trim().replace(/^\||\|$/g, "").split("|").map((c) => c.trim());
      const body = [];
      const head = cells(line);
      i += 2;
      while (i < lines.length && lines[i].includes("|")) body.push(cells(lines[i++]));
      out.append(h("div", { class: "scroll" }, h("table", {}, h("thead", {}, h("tr", {}, head.map((c) => h("th", {}, say(c))))),
        h("tbody", {}, body.map((row) => h("tr", {}, row.map((c) => h("td", {}, say(c)))))))));
    } else if (/^\s*([-*+]|\d+[.)])\s+/.test(line)) {
      const item = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/, stack = [];
      while (i < lines.length && lines[i].trim()) {
        m = lines[i].match(item);
        if (!m) {
          // A line that belongs to the item above it.
          stack.at(-1).list.lastChild.append(" ", ...say(lines[i].trim()).filter(Boolean));
          i++;
          continue;
        }
        const depth = m[1].length;
        while (stack.length > 1 && depth < stack.at(-1).depth) stack.pop();
        if (!stack.length || depth > stack.at(-1).depth) {
          const list = h(/\d/.test(m[2]) ? "ol" : "ul", /^\d/.test(m[2]) ? { start: parseInt(m[2]) } : {});
          (stack.at(-1)?.list.lastChild ?? out).append(list);
          stack.push({ list, depth });
        }
        const check = m[3].match(/^\[([ xX])\]\s+(.*)/);
        stack.at(-1).list.append(check
          ? h("li", { class: check[1] === " " ? "todo" : "todo done" }, say(check[2])) : h("li", {}, say(m[3])));
        i++;
      }
    } else {
      const p = h("p", {}, say(line));
      while (++i < lines.length && lines[i].trim() && !/^\s*(#{1,6}\s|>|```|~~~|[-*+]\s|\d+[.)]\s)/.test(lines[i])) p.append(h("br"), ...say(lines[i]).filter(Boolean));
      out.append(p);
    }
  }
  return out;
}

/// The first sentences of a text without its markup.
export function excerpt(text, length = 140) {
  const plain = text.replace(/^---\n[\s\S]*?\n---\n/, "").replace(/```[\s\S]*?```/g, " ").split("\n").filter((l) => !/^#{1,6}\s/.test(l)).join(" ")
    .replace(/\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g, (_, a, b) => b ?? a).replace(/(^|\s)>\s/g, "$1").replace(/[*_`|]/g, "").replace(/\s+/g, " ").trim();
  return plain.length > length ? `${plain.slice(0, plain.lastIndexOf(" ", length))} …` : plain;
}
