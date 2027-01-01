// Proposals: anybody suggests something, and the people of the project vote.

import { ask, inApp } from "./api.js";
import { capital, h, markdown, stamp, who } from "./core.js";
import { loadProposals, mayEdit, mayManage, myVote, project as projectOf, state } from "./store.js";
import { attempt, avatar, button, confirm, dialog, empty, goto, icon, menu, name, STATES, toast } from "./parts.js";
import { links } from "./notes.js";

const count = (p) => [p.votes.filter(([, yes]) => yes).length, p.votes.filter(([, yes]) => !yes).length];
const needed = (p) => Math.floor(p.voters / 2) + 1;

/// Sends something about a proposal and says so if that decided it.
async function act(p, op, fields) {
  const now = await ask(op, { id: p.id, ...fields });
  await loadProposals(p.project);
  if (now.state === "accepted") toast(`Accepted. It is now task #${now.task}.`);
  else if (now.state === "declined" && p.state !== "declined") toast("Declined.");
}

function ballot(p) {
  const [yes, no] = count(p), missing = Math.max(0, p.voters - yes - no), mine = myVote(p);
  const part = (n, kind) => (n ? h("i", { class: kind, style: { "flex-grow": n } }) : "");
  const choice = (value, label, sign) => h("button", { type: "button", class: `button choice ${value ? "for" : "against"}`, "aria-pressed": String(mine === value), title: mine === value ? "Take back your vote" : null,
    onclick: attempt(() => act(p, "proposal_vote", { yes: mine === value ? null : value })) }, icon(sign, 16), label);
  // Votes can change until something was accepted, or somebody ended it.
  const open = p.state !== "accepted" && !p.decided_by;
  const text = p.state === "open" ? `${yes} for, ${no} against. It takes ${needed(p)} of ${p.voters}.` : `${yes} for, ${no} against`;
  return h("div", { class: "ballot" },
    h("div", { class: "ballot-count" }, h("div", { class: "progress", role: "img", "aria-label": text }, part(yes, "done"), part(no, "against"), part(missing, "")),
      h("div", { class: "byline" }, p.votes.map(([user, voted]) => h("span", { class: `voter ${voted ? "for" : "against"}`, title: `${capital(user)} is ${voted ? "for" : "against"} it`, key: user }, avatar(user, 26), h("i", {}, icon(voted ? "check" : "x", 10)))), h("span", { class: "weak" }, text))),
    open && inApp && mayEdit(projectOf(p.project)) ? h("div", { class: "choices" }, choice(true, "Yes, build it", "check"), choice(false, "No", "x")) : "");
}

function outcome(p) {
  if (p.state === "open") return "";
  const task = p.task && (state.tasks.get(p.project) ?? []).find((t) => t.id === p.task);
  return [h("span", { class: `state ${p.state === "accepted" ? "done" : ""}` }, p.decided_by ? `${capital(p.state)} by ${capital(p.decided_by)}` : capital(p.state)),
    p.task ? h("a", { class: "chip", href: `#/p/${p.project}/tasks/${p.task}` }, icon("tasks", 13), `Task #${p.task}${task ? ` · ${STATES[task.state]}` : ""}`) : ""];
}

function card(p) {
  const own = who(p.by).user === state.me.user, manage = inApp && mayManage(projectOf(p.project));
  const decide = (accept) => attempt(() => act(p, "proposal_decide", { accept }));
  const items = p.state === "accepted" ? [] : [
    manage && { icon: "check", label: "Accept without waiting for votes", run: decide(true) },
    manage && p.state === "open" && { icon: "x", label: "Decline without waiting for votes", run: decide(false) },
    !manage && own && inApp && p.state === "open" && { icon: "x", label: "Take it back", run: () => confirm("Take back the proposal?", "Nobody can vote on it any more. It stays in the list as declined.", "Take it back", () => act(p, "proposal_decide", { accept: false })) },
  ].filter(Boolean);
  return h("article", { class: `card proposal ${p.state}`, id: `proposal-${p.id}`, key: p.id },
    h("header", {}, h("div", { class: "grow" }, h("h3", {}, p.title), h("div", { class: "byline" }, avatar(p.by, 22), name(p.by), stamp(p.created))), outcome(p),
      items.length ? button("", (e) => menu(e, items), { icon: "more", title: "More about the proposal", kind: "quiet" }) : ""),
    p.body ? markdown(p.body, links(p.project, "")) : "", ballot(p));
}

export function proposalsView({ project, rest }) {
  let wanted = Number(rest[0]) || null;
  /// An address can name a proposal before the proposals have arrived.
  function find() {
    const at = wanted && document.getElementById(`proposal-${wanted}`);
    if (!at) return;
    wanted = null;
    at.scrollIntoView({ block: "center" });
    at.classList.add("glow");
  }
  return {
    title: "Proposals",
    move(params) {
      wanted = Number(params.rest[0]) || null;
      return true;
    },
    render() {
      const list = state.proposals.get(project), may = mayEdit(projectOf(project));
      const open = (list ?? []).filter((p) => p.state === "open"), rest = (list ?? []).filter((p) => p.state !== "open");
      if (wanted) queueMicrotask(find);
      return h("div", { class: "page narrow proposals" },
        h("header", { class: "page-head" }, h("h1", {}, "Proposals"), may ? button("Suggest something", () => newProposal(project), { icon: "bulb", kind: "primary" }) : ""),
        h("p", { class: "weak" }, "People and agents suggest what could be built. Everyone who works on the project has one vote. If more than half are for it, it becomes a task."),
        !list ? h("div", { class: "card" }, empty("bulb", "Nothing to show", "The server does not know proposals yet, or it cannot be reached right now."))
          : !list.length ? h("div", { class: "card" }, empty("bulb", "No proposals yet", "An idea for the project? Suggest it, and the others can vote."))
            : [open.length ? open.map(card) : h("p", { class: "hollow" }, "Nothing is up for a vote."),
              rest.length ? [h("h2", {}, "Decided"), rest.map(card)] : ""]);
    },
  };
}

export function newProposal(project) {
  let title = "", body = "", mine = true;
  dialog("Suggest something", (close) => h("form", { onsubmit: attempt(async (e) => {
    e.preventDefault();
    if (!title.trim()) throw new Error("Please enter a title.");
    const made = await ask("proposal_add", { project, title, body, by: state.me.user });
    close();
    if (mine) await act(made, "proposal_vote", { yes: true });
    else await loadProposals(project);
    goto(`#/p/${project}/proposals`);
  }) }, h("label", {}, "What do you suggest?", h("input", { required: true, maxlength: 200, placeholder: "for example a dark mode", oninput: (e) => { title = e.target.value; } })),
  h("label", {}, "What is it good for?", h("textarea", { rows: 4, maxlength: 8000, placeholder: "A few sentences help the others to decide", oninput: (e) => { body = e.target.value; } })),
  h("label", { class: "check" }, h("input", { type: "checkbox", checked: mine, onchange: (e) => { mine = e.target.checked; } }), "I vote for it"),
  h("footer", {}, button("Cancel", close), button("Suggest", null, { kind: "primary", type: "submit" }))));
}
