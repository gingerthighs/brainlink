// What the page knows. Views read `state`, and are painted again on a change.

import { ask, inApp, live, local } from "./api.js";
import { introduce, spreadTones, who } from "./core.js";

export const state = {
  /// "start", "signin" (web page), "join" (app without a server) or "ready".
  phase: "start",
  problem: "",
  me: { user: "", owner: true, device: "", connected: true },
  projects: [],
  people: [],
  beats: new Map(),
  moments: [],
  agents: [],
  devices: [],
  tasks: new Map(),
  /// By project. A project is missing if the server does not know proposals.
  proposals: new Map(),
  claims: new Map(),
  chats: new Map(),
  history: new Map(),
  graph: { nodes: [], links: [] },
  /// The server of the web page, or the version check of the app.
  server: null,
  update: { state: "unknown" },
};

const watchers = new Set();
/// `run(event)` is called after every change, with the event that caused it.
export function watch(run) {
  watchers.add(run);
  return () => watchers.delete(run);
}
export const changed = (event = {}) => watchers.forEach((run) => run(event));

/// Runs `job` once things have been quiet for a moment.
function calm(job, ms) {
  let timer;
  return () => {
    clearTimeout(timer);
    timer = setTimeout(job, ms);
  };
}

const quiet = (promise) => promise.catch(() => null);

/// Without a connection the app shows what it saw last.
const LAST = "brainlink-last";
const keepLast = calm(() => {
  if (!inApp || !state.me.connected) return;
  const { people, moments, devices, graph } = state;
  try {
    localStorage.setItem(LAST, JSON.stringify({ user: state.me.user, people, moments, devices, graph, beats: [...state.beats], tasks: [...state.tasks], proposals: [...state.proposals] }));
  } catch { /* more than the storage holds */ }
}, 3000);
function recall() {
  const last = JSON.parse(localStorage.getItem(LAST) ?? "null");
  if (last?.user !== state.me.user) return;
  const { people, moments, devices, graph } = last;
  Object.assign(state, { people, moments, devices, graph, beats: new Map(last.beats), tasks: new Map(last.tasks), proposals: new Map(last.proposals) });
}

export const isOnline = () => state.online !== false && state.me.connected !== false;

/// Nobody knows who is there while the connection is gone.
function lost() {
  state.people = state.people.map((p) => ({ ...p, online: false }));
  state.devices = state.devices.map((d) => ({ ...d, online: false }));
  state.agents = [];
}

// --- loading -------------------------------------------------------------------

export async function load() {
  if (inApp) {
    const status = await local("status").catch((e) => ({ problem: e.message }));
    if (status.problem) {
      state.problem = status.problem;
      return changed();
    }
    state.problem = "";
    state.me = status;
    state.online = status.connected;
    state.projects = status.projects;
    state.phase = status.joined ? "ready" : "join";
    if (!status.joined) return changed();
    if (!status.connected && !state.graph.nodes.length) recall();
  }
  const [pulse, projects, agents, devices, chats] = await Promise.all([
    quiet(ask("pulse", { zone: -new Date().getTimezoneOffset() })), inApp ? null : ask("project_list"),
    quiet(ask("agent_list", { project: null })), quiet(ask("device_list")), quiet(inApp ? local("chats") : ask("chats"))]);
  if (projects) state.projects = projects.projects;
  // A server from before this version does not know the question.
  state.old = !pulse && state.me.connected && Boolean(agents);
  if (pulse) {
    state.people = pulse.people;
    state.beats = new Map(pulse.projects.map((b) => [b.project, b]));
    state.moments = pulse.moments;
  } else if (!state.people.length) {
    const names = new Set([state.me.user, ...state.projects.flatMap((p) => p.members.map((m) => m[0]))]);
    state.people = [...names].filter(Boolean).sort().map((name) => ({ name, owner: false, online: name === state.me.user, seen: 0 }));
  }
  if (!pulse && devices) {
    for (const p of state.people) {
      const own = devices.devices.filter((d) => d.user === p.name);
      p.online ||= own.some((d) => d.online);
      p.seen = Math.max(p.seen, ...own.map((d) => d.last_seen));
    }
  }
  if (agents) {
    state.agents = agents.agents;
    introduce(state.agents);
  }
  if (devices) state.devices = devices.devices;
  if (chats) setChats(chats.messages);
  if (!isOnline()) lost();
  spreadTones(state.projects.map((p) => p.id));
  spreadTones(state.people.map((p) => p.name));
  state.phase = "ready";
  changed();
  await Promise.all([loadGraph(), ...state.projects.map((p) => loadTasks(p.id)), ...state.projects.map((p) => loadClaims(p.id)), ...state.projects.map((p) => loadProposals(p.id)),
    ...[...state.history.keys()].map(loadHistory)]);
  changed();
  keepLast();
}

/// An older server only knows the files, without titles and links.
async function plainList() {
  const lists = await Promise.all(state.projects.map(async (p) => {
    const res = await quiet(ask("note_list", { project: p.id }));
    return (res?.notes ?? []).filter((n) => !n.deleted).map((n) => ({ project: p.id, path: n.path, title: n.path.split("/").pop().replace(/\.md$/, ""), words: 0, created: n.updated, updated: n.updated, by: n.by }));
  }));
  return { nodes: lists.flat(), links: [] };
}

export async function loadGraph() {
  const graph = await quiet(ask("graph", { project: null })) ?? (state.old ? await plainList() : null);
  if (!graph) return;
  state.graph = graph;
  changed({ what: "graph" });
}

export async function loadTasks(project) {
  const res = await quiet(ask("task_list", { project, include_done: true }));
  if (res) state.tasks.set(project, res.tasks);
}

export async function loadProposals(project) {
  const res = await quiet(ask("proposal_list", { project }));
  if (res) state.proposals.set(project, res.proposals);
  changed();
}

async function loadClaims(project) {
  const res = await quiet(ask("claim_list", { project }));
  if (res) state.claims.set(project, res.claims);
}

export async function loadHistory(conv) {
  const res = await quiet(inApp ? local("history", { conv, limit: 300 }) : ask("msg_history", { conv, before: null, limit: 200 }));
  state.history.set(conv, res?.messages ?? state.history.get(conv) ?? []);
  changed({ what: "history", conv });
}

const loadPulse = calm(async () => {
  const pulse = await quiet(ask("pulse", { zone: -new Date().getTimezoneOffset() }));
  if (!pulse) return;
  state.people = pulse.people;
  state.beats = new Map(pulse.projects.map((b) => [b.project, b]));
  state.moments = pulse.moments;
  changed();
}, 500);
const graphSoon = calm(loadGraph, 700);
const loadSoon = calm(load, 150);

// --- events --------------------------------------------------------------------

function hear(event) {
  if (event.event === "link") {
    state.online = event.connected;
    if (event.connected) return loadSoon();
    lost();
    return changed();
  }
  if (event.event === "resync" || event.event === "projects_changed") return loadSoon();
  switch (event.event) {
    case "message":
      addMessage(event);
      loadPulse();
      break;
    case "agent": {
      const at = state.agents.findIndex((a) => a.handle === event.handle);
      if (at < 0) state.agents.push(event);
      else state.agents[at] = event;
      introduce([event]);
      break;
    }
    case "task": {
      const list = state.tasks.get(event.project) ?? [], at = list.findIndex((t) => t.id === event.id);
      if (at < 0) list.push(event);
      else list[at] = event;
      state.tasks.set(event.project, list);
      loadPulse();
      break;
    }
    case "note_changed":
      graphSoon();
      loadPulse();
      break;
    case "claims_changed":
      loadClaims(event.project).then(() => changed());
      break;
  }
  changed(event);
}

export function connect(onSignOut) {
  live(hear, onSignOut);
  // Times such as "5 minutes ago" grow older by themselves.
  setInterval(() => document.hidden || changed(), 30000);
}

// --- chats -----------------------------------------------------------------------

const READ = "brainlink-read";
let read = JSON.parse(localStorage.getItem(READ) ?? "null");

function setChats(messages) {
  state.chats = new Map(messages.map((m) => [m.conv, m]));
  if (!read) {
    read = Object.fromEntries(messages.map((m) => [m.conv, m.seq]));
    localStorage.setItem(READ, JSON.stringify(read));
  }
}

function addMessage(message) {
  const old = state.chats.get(message.conv);
  if (!old || old.seq < message.seq) state.chats.set(message.conv, message);
  const list = state.history.get(message.conv);
  if (list && !list.some((m) => m.id === message.id)) list.push(message);
}

export const lastRead = (conv) => read?.[conv] ?? 0;
export function unread(conv) {
  const last = state.chats.get(conv);
  return Boolean(last) && last.from !== state.me.user && last.seq > lastRead(conv);
}
export function markRead(conv) {
  const last = state.chats.get(conv);
  if (!last || lastRead(conv) >= last.seq) return;
  read = { ...read, [conv]: last.seq };
  localStorage.setItem(READ, JSON.stringify(read));
  changed();
}

/// Whether a chat is with the reader. People see the private chats of their
/// agents too, but nobody has to answer those.
const withMe = (conv) => conv.startsWith("#") || conv.split("|").includes(state.me.user);
export const unreadPrivate = () => privateChats().filter((m) => withMe(m.conv) && unread(m.conv)).length;
export const privateChats = () => [...state.chats.values()].filter((m) => !m.conv.startsWith("#")).sort((a, b) => b.seq - a.seq);
/// The other side of a private chat.
export function partner(conv) {
  const sides = conv.split("|");
  return sides.find((s) => s !== state.me.user) ?? sides[0];
}

// --- questions views ask ------------------------------------------------------------

export const project = (id) => state.projects.find((p) => p.id === id);
export const activeAgents = (id) => state.agents.filter((a) => a.state !== "gone" && (!id || a.project === id));
export const mayEdit = (p) => inApp && p && p.access !== "read";
export const mayManage = (p) => state.me.owner || p?.access === "admin";
const PATIENCE = 30 * 60000;
/// Why a task does not get on without a person, or nothing.
export function stuck(task) {
  if (task.state === "blocked") return task.body.split("\n").filter(Boolean).at(-1)?.replace(/^\[[^\]]+\]\s*/, "") || "Cannot go on alone.";
  if (task.state === "done") return "";
  if (task.assignee && !task.assignee.includes("/")) return task.assignee === state.me.user ? "This task is for you." : "";
  // Everybody looks after their own tasks. The page of the server shows all.
  const mine = !state.me.user || [task.by, task.assignee].some((x) => x?.split("/")[0] === state.me.user);
  if (!mine || Date.now() - task.updated < PATIENCE) return "";
  const agent = state.agents.find((a) => a.handle === task.assignee);
  if (!task.assignee && project(task.project)?.deal === false) return "";
  if (!task.assignee) return "Free for a while, but no agent can take it.";
  if (agent?.state === "working") return "";
  return task.state === "doing" ? `“${who(task.assignee).name}” stopped without finishing it.` : `“${who(task.assignee).name}” did not start.`;
}

/// Every task that waits for a person.
export const blocked = () => [...state.tasks.values()].flat().filter(stuck);

/// Whether the reader is for a proposal, or nothing.
export const myVote = (p) => p.votes.find(([user]) => user === state.me.user)?.[1];
/// Proposals that wait for the vote of the reader.
export const undecided = (id) => [...state.proposals.values()].flat()
  .filter((p) => p.state === "open" && (!id || p.project === id) && mayEdit(project(p.project)) && myVote(p) == null);

/// What waits for a person: stuck tasks, messages to the reader, and votes.
export function waiting() {
  const mine = [...state.chats.values()].filter((m) => unread(m.conv) && withMe(m.conv) && inApp
    && (!m.conv.startsWith("#") || m.mentions?.some((x) => x === state.me.user || x === "all")));
  return [...mine.map((message) => ({ message, at: message.at })), ...blocked().map((task) => ({ task, at: task.updated })),
    ...undecided().map((proposal) => ({ proposal, at: proposal.created }))]
    .sort((a, b) => b.at - a.at);
}

/// Neighbours of a note: mentions in both directions, and similar notes.
export function neighbours(projectId, path) {
  const { nodes, links } = state.graph;
  const at = nodes.findIndex((n) => n.project === projectId && n.path === path);
  const out = { links: [], near: [] };
  if (at < 0) return out;
  for (const l of links) {
    if (l.a !== at && l.b !== at) continue;
    (l.near ? out.near : out.links).push(nodes[l.a === at ? l.b : l.a]);
  }
  return out;
}
